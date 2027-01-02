use std::{
    collections::HashSet,
    sync::{Arc, Mutex},
};

use super::*;
use crate::model::{
    AdminErrorKind, MutationActor, accounts::AccountRecord,
    provider_credentials::AccountQualityProbeStart,
};
use crate::ports::provider::ProviderAdmin;
use ovload_core::account::{AccountQualitySnapshot, AccountQualityState};
use ovload_core::error::GatewayErrorKind;

const QUESTION_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

struct QualityProbeGuard {
    in_flight: Arc<Mutex<HashSet<String>>>,
    account_id: String,
}

impl QualityProbeGuard {
    fn try_acquire(in_flight: &Arc<Mutex<HashSet<String>>>, account_id: &str) -> Option<Self> {
        let mut active = in_flight
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if active.insert(account_id.to_owned()) {
            Some(Self {
                in_flight: Arc::clone(in_flight),
                account_id: account_id.to_owned(),
            })
        } else {
            None
        }
    }
}

impl Drop for QualityProbeGuard {
    fn drop(&mut self) {
        self.in_flight
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&self.account_id);
    }
}

async fn record_probe_error_with(
    accounts: &dyn AccountStore,
    id: &ProviderAccountId,
    audit: Option<&MutationContext>,
    mut snapshot: AccountQualitySnapshot,
    message: &str,
    now: chrono::DateTime<Utc>,
) -> Result<(), AdminError> {
    snapshot.consecutive_errors = snapshot.consecutive_errors.saturating_add(1);
    let delay = 15_i64 << (snapshot.consecutive_errors - 1).min(2);
    snapshot.deferred_until = Some(now + Duration::minutes(delay));
    snapshot.last_probe_error = Some(message.to_owned());
    accounts
        .save_quality_status(id.as_str(), &snapshot, audit)
        .await
        .map_err(|error| map_store_error(error, "quality status"))?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn execute_probe_questions(
    accounts: Arc<dyn AccountStore>,
    probe: Arc<dyn AccountProbe>,
    provider: Arc<dyn ProviderAdmin>,
    id: ProviderAccountId,
    model: UpstreamModelId,
    effort: Option<String>,
    audit: Option<MutationContext>,
    manual_override: bool,
    mut snapshot: AccountQualitySnapshot,
) -> Result<AccountQualitySnapshot, AdminError> {
    let mut rng = SplitMix64(uuid::Uuid::new_v4().as_u128() as u64);
    let mut score = 0;
    let mut total = 0;
    let mut tokens = None;
    for puzzle in [candies, trace, constraints] {
        if total == 2 && score != 1 {
            break;
        }
        let (question, answer) = puzzle(&mut rng);
        let prompt =
            format!("{question}\nEnd your response with a final line FINAL_ANSWER: <integer>.");
        let result = match prepare_probe_with(
            &probe,
            provider.as_ref(),
            &id,
            &model,
            &prompt,
            "text",
            effort.as_deref().or(Some("medium")),
        )
        .await
        {
            Ok((_, dispatch)) => match tokio::time::timeout(QUESTION_TIMEOUT, dispatch).await {
                Ok(outcome) => outcome.map_err(|error| {
                    let rejected = matches!(
                        error.kind(),
                        GatewayErrorKind::InvalidRequest | GatewayErrorKind::ModelNotFound
                    ) || matches!(error.upstream_status(), Some(400 | 404));
                    let code = error.kind().as_str();
                    let message = error.upstream_status().map_or_else(
                        || code.to_owned(),
                        |status| format!("HTTP {status}: {code}"),
                    );
                    (AdminError::bad_gateway(message), rejected)
                }),
                Err(_) => Err((AdminError::bad_gateway("timeout"), false)),
            },
            Err(error) => {
                let rejected = error.kind() == AdminErrorKind::Invalid;
                Err((error, rejected))
            }
        };
        let result = match result {
            Ok(result) => result,
            Err((error, true)) if manual_override => return Err(error),
            Err((error, _)) => {
                record_probe_error_with(
                    accounts.as_ref(),
                    &id,
                    audit.as_ref(),
                    snapshot,
                    error.message(),
                    Utc::now(),
                )
                .await?;
                return Err(error);
            }
        };
        total += 1;
        score += u8::from(extract_final_answer(&result.text.concat()) == Some(answer));
        if let Some(count) = result
            .usage
            .and_then(|usage| usage.reasoning_output_tokens)
        {
            tokens = Some(count.saturating_add(tokens.unwrap_or_default()));
        }
    }
    record_score(&mut snapshot, score, total);
    snapshot.model = Some(model.as_str().to_owned());
    snapshot.reasoning_tokens = tokens;
    snapshot.checked_at = Some(Utc::now());
    snapshot.revision = accounts
        .save_quality_status(id.as_str(), &snapshot, audit.as_ref())
        .await
        .map_err(|error| map_store_error(error, "quality status"))?;
    Ok(snapshot)
}

impl DefaultAccountsService {
    async fn quality_model(
        &self,
        provider: &dyn ProviderAdmin,
        id: &ProviderAccountId,
        account: &AccountRecord,
        requested: Option<UpstreamModelId>,
    ) -> Result<UpstreamModelId, AdminError> {
        let explicit = requested.is_some();
        let candidate = match requested {
            Some(model) => Some(model),
            None => self.settings.load_runtime_settings().await
                .map_err(|error| map_store_error(error, "quality policy"))?
                .values.quality_probe.provider_models.remove(&account.provider_kind),
        };
        if let Some(model) = candidate {
            if provider.resolve_connection_test_kind(id, account, model.as_str()).await
                .map_err(|error| map_provider_error(error, "quality model"))? == Some("text")
            {
                if explicit {
                    let models = provider.connection_test_models(id, account).await
                        .map_err(|error| map_provider_error(error, "quality models"))?;
                    if !models.is_empty()
                        && !models.iter().any(|entry| entry.id == model.as_str() && entry.kind == "text")
                    {
                        return Err(AdminError::invalid("Unsupported quality probe model"));
                    }
                }
                return Ok(model);
            }
            if explicit {
                return Err(AdminError::invalid("Unsupported quality probe model"));
            }
        }
        let model = provider.connection_test_models(id, account).await
            .map_err(|error| map_provider_error(error, "quality models"))?
            .into_iter().filter(|model| model.kind == "text")
            .min_by_key(|model| {
                let name = model.id.to_ascii_lowercase();
                !["gpt-6", "o3", "o4", "opus", "sonnet", "gemini-2.5-pro", "gemini-3", "grok-4"]
                    .iter().any(|pattern| name.contains(pattern))
            })
            .ok_or_else(|| AdminError::invalid("No text model available"))?;
        UpstreamModelId::new(model.id).map_err(|_| AdminError::invalid("Invalid quality model"))
    }

    pub(super) async fn probe_quality(
        &self,
        context: &MutationContext,
        id: &ProviderAccountId,
        requested: Option<UpstreamModelId>,
        effort: Option<&str>,
    ) -> Result<AccountQualitySnapshot, AdminError> {
        let Some(_guard) = QualityProbeGuard::try_acquire(&self.quality_probes_in_flight, id.as_str()) else {
            return Err(AdminError::conflict("Quality probe already in progress"));
        };
        let (item, provider) = self.provider_for_account(id).await?;
        let audit = (!matches!(context.actor, MutationActor::System)).then(|| context.clone());
        let manual_override = audit.is_some() && requested.is_some();
        let model = self.quality_model(provider.as_ref(), id, &item.account, requested).await;
        let snapshot = item.account.quality.unwrap_or_default();
        let model = match model {
            Ok(model) => model,
            Err(error) => {
                if !manual_override || error.kind() != AdminErrorKind::Invalid {
                    record_probe_error_with(
                        self.accounts.as_ref(),
                        id,
                        audit.as_ref(),
                        snapshot,
                        error.message(),
                        Utc::now(),
                    )
                    .await?;
                }
                return Err(error);
            }
        };
        execute_probe_questions(
            Arc::clone(&self.accounts),
            Arc::clone(&self.probe),
            provider,
            id.clone(),
            model,
            effort.map(str::to_owned),
            audit,
            manual_override,
            snapshot,
        )
        .await
    }

    pub(super) async fn begin_quality_probe(
        &self,
        context: &MutationContext,
        id: &ProviderAccountId,
        requested: Option<UpstreamModelId>,
        effort: Option<String>,
    ) -> Result<AccountQualityProbeStart, AdminError> {
        let (item, provider) = self.provider_for_account(id).await?;
        let audit = (!matches!(context.actor, MutationActor::System)).then(|| context.clone());
        let manual_override = audit.is_some() && requested.is_some();
        let model = self
            .quality_model(provider.as_ref(), id, &item.account, requested)
            .await?;
        let current_quality = item.account.quality.clone();
        let response = AccountQualityProbeStart {
            account_id: id.as_str().to_owned(),
            model: model.as_str().to_owned(),
            probing: true,
            quality_status: current_quality.clone(),
        };
        let Some(guard) =
            QualityProbeGuard::try_acquire(&self.quality_probes_in_flight, id.as_str())
        else {
            return Ok(response);
        };
        let accounts = Arc::clone(&self.accounts);
        let probe = Arc::clone(&self.probe);
        let account_id = id.clone();
        let snapshot = current_quality.unwrap_or_default();
        tokio::spawn(async move {
            let _guard = guard;
            if let Err(error) = execute_probe_questions(
                accounts,
                probe,
                provider,
                account_id.clone(),
                model,
                effort,
                audit,
                manual_override,
                snapshot,
            )
            .await
            {
                tracing::warn!(
                    account_id = %account_id,
                    kind = ?error.kind(),
                    message = error.message(),
                    "Background quality probe failed"
                );
            }
        });
        Ok(response)
    }
}

fn record_score(snapshot: &mut AccountQualitySnapshot, score: u8, total: u8) {
    use AccountQualityState::{Degraded, Normal, Suspected};
    snapshot.state = match score {
        0 => Degraded,
        1 if snapshot.state == Degraded || snapshot.consecutive_suspected >= 1 => Degraded,
        1 => Suspected,
        _ => Normal,
    };
    snapshot.consecutive_suspected = if score == 1 {
        snapshot.consecutive_suspected.saturating_add(1)
    } else {
        0
    };
    snapshot.score = score;
    snapshot.total = total;
    snapshot.consecutive_errors = 0;
    snapshot.last_probe_error = None;
    snapshot.deferred_until = None;
}

fn extract_final_answer(text: &str) -> Option<i64> {
    let line = text.lines().rev().find(|line| !line.trim().is_empty())?;
    let (mut label, mut token) = line.trim().split_once(':')?;
    // Emphasis can end before the colon, just after it, or around the entire line.
    while let Some(marker @ ('*' | '`' | '_')) = label.chars().next() {
        label = &label[1..];
        if let Some(inner) = label.strip_suffix(marker) {
            label = inner;
        } else if let Some(rest) = token.strip_prefix(marker) {
            token = rest;
        } else {
            token = token.strip_suffix(marker)?;
        }
    }
    if !label.trim().eq_ignore_ascii_case("FINAL_ANSWER") {
        return None;
    }
    token = token.trim();
    while let Some(marker @ ('*' | '`' | '_')) = token.chars().next() {
        token = token[1..].strip_suffix(marker)?.trim();
    }
    token.parse().ok()
}

struct SplitMix64(u64);

impl SplitMix64 {
    fn draw(&mut self, bound: u64) -> i64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        ((z ^ (z >> 31)) % bound) as i64
    }
}

fn minimum_draws([ac, a_s, pc, ps, mc, ms]: [i64; 6]) -> i64 {
    let mut best = ac + a_s + pc + ps + mc + ms;
    for c in 0..=ac + pc + mc {
        for s in 0..=a_s + ps + ms {
            // An adversary can omit a whole shape's target flavors or one flavor entirely.
            if c <= mc || s <= ms || (c <= pc + mc && s <= ps + ms)
                || (c <= ac + mc && s <= a_s + ms)
            {
                continue;
            }
            best = best.min(c + s);
        }
    }
    best
}

fn candies(rng: &mut SplitMix64) -> (String, i64) {
    let counts = std::array::from_fn(|_| 4 + rng.draw(9));
    let [ac, a_s, pc, ps, mc, ms] = counts;
    (format!("A black bag contains candies (circles, stars): Apple ({ac}, {a_s}), Peach ({pc}, {ps}), Melon ({mc}, {ms}). You can distinguish shapes by touch, but learn flavor only after drawing. Fix the number of each shape to draw without replacement in advance. What minimum total guarantees an Apple and a Peach of opposite shapes, in either order?"), minimum_draws(counts))
}

fn trace(rng: &mut SplitMix64) -> (String, i64) {
    let (mut x, mut y) = (rng.draw(31) + 1, rng.draw(31) + 1);
    let mut prompt = format!("Start x={x}, y={y}. Apply these steps in order:");
    for step in 1..=7 {
        let n = rng.draw(13) + 2;
        let instruction = match rng.draw(3) {
            0 => {
                if x % 2 == 0 { y += n; } else { x -= n; }
                format!("If x is even add {n} to y, else subtract {n} from x.")
            }
            1 => {
                if x > y { x -= n; } else { y += x; }
                format!("If x > y subtract {n} from x, else add x to y.")
            }
            _ => {
                if y % 3 == 0 { x += y; } else { y -= n; }
                format!("If y is divisible by 3 add y to x, else subtract {n} from y.")
            }
        };
        prompt.push_str(&format!("\n{step}. {instruction}"));
    }
    prompt.push_str("\nWhat is 3*x - 2*y?");
    (prompt, 3 * x - 2 * y)
}

fn constraints(rng: &mut SplitMix64) -> (String, i64) {
    let lo = 10 + rng.draw(90);
    let hi = lo + 100 + rng.draw(200);
    let (m, d, k) = (3 + rng.draw(4), 7 + rng.draw(5), 6 + rng.draw(8));
    let (a, b) = (rng.draw(m as u64), rng.draw(d as u64));
    let count = (lo..=hi).filter(|&n| {
        n % m == a && n % d != b && n / 100 + n / 10 % 10 + n % 10 >= k
    }).count();
    (format!("Count integers n from {lo} to {hi} inclusive with n mod {m} = {a}, n mod {d} != {b}, and decimal digit sum at least {k}."), count as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairing_matches_independent_flavor_subset_search() {
        assert_eq!(minimum_draws([7, 7, 9, 6, 8, 4]), 21);
        for seed in 0..1000 {
            let mut rng = SplitMix64(seed);
            let counts = std::array::from_fn(|_| 4 + rng.draw(9));
            let [ac, a_s, pc, ps, mc, ms] = counts;
            // Enumerate subsets of available target flavors, always retaining all melons.
            let mut expected = i64::MAX;
            for c in 0..=ac + pc + mc {
                let mut avoidable_stars = 0;
                for apple in [0, ac] {
                    for peach in [0, pc] {
                        if apple + peach + mc >= c {
                            let stars = ms + if apple == 0 { ps } else { 0 }
                                + if peach == 0 { a_s } else { 0 };
                            avoidable_stars = avoidable_stars.max(stars);
                        }
                    }
                }
                if avoidable_stars < a_s + ps + ms {
                    expected = expected.min(c + avoidable_stars + 1);
                }
            }
            assert_eq!(minimum_draws(counts), expected, "seed {seed}");
        }
    }

    #[test]
    fn answers_require_one_signed_integer_on_the_last_nonempty_line() {
        assert_eq!(extract_final_answer("FINAL_ANSWER: 2\nfinal_answer: -17"), Some(-17));
        assert_eq!(extract_final_answer("FINAL_ANSWER: +21\r\n"), Some(21));
        for valid in [
            "**FINAL_ANSWER: 21**", "**FINAL_ANSWER:** 21", "__FINAL_ANSWER__: `21`",
            "**FINAL_ANSWER:** **21**", "**FINAL_ANSWER**: **21**", "_FINAL_ANSWER: `21`_",
            "explanation\n  FINAL_ANSWER: **21**\n \n", "`FINAL_ANSWER:` _21_",
        ] {
            assert_eq!(extract_final_answer(valid), Some(21), "{valid}");
        }
        assert_eq!(extract_final_answer("`FINAL_ANSWER: -17`"), Some(-17));
        for invalid in [
            "", "21", "x FINAL_ANSWER: 1", "FINAL_ANSWER: 1.0", "FINAL_ANSWER: 1 2",
            "FINAL_ANSWER: 2\nFINAL_ANSWER: ?", "FINAL_ANSWER: 9223372036854775808",
            "FINAL_ANSWER: 21\nActually, 22", "FINAL_ANSWER: 1 FINAL_ANSWER: 2",
            "FINAL ANSWER: 21", "FINAL_ANSWER:: 21", "**FINAL_ANSWER: 21", "FINAL_ANSWER: `21*",
        ] {
            assert_eq!(extract_final_answer(invalid), None, "{invalid}");
        }
    }

    #[test]
    fn repeated_suspicion_promotes_and_success_clears_errors() {
        use AccountQualityState::{Degraded, Normal, Suspected};
        let mut snapshot = AccountQualitySnapshot {
            consecutive_errors: 3,
            last_probe_error: Some("timeout".into()),
            deferred_until: Some(Utc::now()),
            schedule_override: Some(false),
            ..Default::default()
        };
        for (score, total, state, streak) in [
            (1, 3, Suspected, 1), (1, 3, Degraded, 2), (1, 3, Degraded, 3),
            (1, 3, Degraded, 4), (2, 3, Normal, 0), (0, 2, Degraded, 0),
            (1, 3, Degraded, 1), (2, 2, Normal, 0),
        ] {
            record_score(&mut snapshot, score, total);
            assert_eq!((snapshot.state, snapshot.consecutive_suspected), (state, streak));
            assert_eq!(snapshot.consecutive_errors, 0);
            assert_eq!(snapshot.schedule_override, Some(false));
            assert!(snapshot.last_probe_error.is_none() && snapshot.deferred_until.is_none());
        }
    }

    #[test]
    fn probe_guard_enforces_single_flight_and_releases_on_drop() {
        let in_flight = Arc::new(Mutex::new(HashSet::new()));
        let first = QualityProbeGuard::try_acquire(&in_flight, "acct_1");
        assert!(first.is_some());
        assert!(QualityProbeGuard::try_acquire(&in_flight, "acct_1").is_none());
        assert!(QualityProbeGuard::try_acquire(&in_flight, "acct_2").is_some());
        drop(first);
        assert!(QualityProbeGuard::try_acquire(&in_flight, "acct_1").is_some());
    }
}
