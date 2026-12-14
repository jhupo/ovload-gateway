//! Offline rendering of immutable bilingual legal publication artifacts.

use std::{
    io::Error,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use ovload_admin::{
    model::legal::{FrozenDraft, LegalLocale, LegalSection, MAX_PDF_BYTES},
    ports::legal::{LegalRenderer, RenderedLegal},
};
use serde::Deserialize;
use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _},
    process::Command,
};

const MAX_RENDER_RESPONSE: u64 = 1024 * 1024;

pub struct ChromiumLegalRenderer {
    script: PathBuf,
}

impl ChromiumLegalRenderer {
    pub fn from_environment() -> Self {
        Self {
            script: std::env::var_os("CPR_LEGAL_RENDERER_PATH")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("/app/legal-renderer/pdf-renderer.js")),
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Markup {
    Rendered { html: String, search: Vec<String> },
    InvalidMarkdown,
}

#[async_trait]
impl LegalRenderer for ChromiumLegalRenderer {
    async fn render(
        &self,
        draft: &FrozenDraft,
        locale: LegalLocale,
        effective_at: DateTime<Utc>,
    ) -> Result<RenderedLegal, &'static str> {
        tokio::time::timeout(
            Duration::from_secs(8),
            self.render_document(draft, locale, effective_at),
        )
        .await
        .map_err(|_| "renderer_timeout")?
    }
}

impl ChromiumLegalRenderer {
    async fn render_document(
        &self,
        draft: &FrozenDraft,
        locale: LegalLocale,
        effective_at: DateTime<Utc>,
    ) -> Result<RenderedLegal, &'static str> {
        let render_dir = tempfile::tempdir().map_err(|_| "renderer_unavailable")?;
        let sections: Vec<LegalSection> = draft
            .content
            .sections
            .iter()
            .map(|section| LegalSection {
                id: section.id.clone(),
                level: section.level,
                title: section.titles.get(locale).clone(),
                markdown: section.markdown.get(locale).clone(),
            })
            .collect();
        let input = serde_json::to_vec(&serde_json::json!({
            "title": draft.content.titles.get(locale),
            "version": draft.content.version,
            "effective_at": effective_at,
            "locale": locale.as_str(),
            "sections": sections,
        }))
        .map_err(|_| "invalid_draft")?;
        let script = std::path::absolute(&self.script).map_err(|_| "renderer_unavailable")?;
        let markup = generate_markup(render_dir.path(), &script, &input)
            .await
            .map_err(|_| "renderer_unavailable")?;

        let Markup::Rendered { html, search } = markup else {
            return Err("invalid_markdown");
        };
        if search.len() != sections.len() {
            return Err("invalid_artifacts");
        }

        let input_file = render_dir.path().join("document.html");
        let pdf_file = render_dir.path().join("document.pdf");
        tokio::fs::write(&input_file, html)
            .await
            .map_err(|_| "renderer_unavailable")?;
        let input_url =
            reqwest::Url::from_file_path(input_file).map_err(|_| "renderer_unavailable")?;
        let status = isolated_command("chromium", render_dir.path())
            .args([
                "--headless",
                "--no-sandbox",
                "--disable-background-networking",
                "--disable-component-update",
                "--disable-dev-shm-usage",
                "--disable-extensions",
                "--disable-gpu",
                "--disable-sync",
                "--no-first-run",
                "--no-pdf-header-footer",
                "--no-default-browser-check",
                "--host-resolver-rules=MAP * ~NOTFOUND",
                "--proxy-server=http://127.0.0.1:9",
                "--proxy-bypass-list=<-loopback>",
                "--user-data-dir=profile",
                "--print-to-pdf=document.pdf",
            ])
            .arg(input_url.as_str())
            .status()
            .await
            .map_err(|_| "renderer_unavailable")?;
        if !status.success() {
            return Err("pdf_generation_failed");
        }
        let pdf = read_pdf(&pdf_file).await?;
        Ok(RenderedLegal { pdf, search })
    }
}

async fn read_pdf(path: &Path) -> Result<Vec<u8>, &'static str> {
    let file = tokio::fs::File::open(path)
        .await
        .map_err(|_| "pdf_generation_failed")?;
    let mut pdf = Vec::new();
    file.take(MAX_PDF_BYTES as u64 + 1)
        .read_to_end(&mut pdf)
        .await
        .map_err(|_| "pdf_generation_failed")?;
    if pdf.len() > MAX_PDF_BYTES || !pdf.starts_with(b"%PDF-") {
        return Err("invalid_pdf");
    }
    Ok(pdf)
}

async fn generate_markup(directory: &Path, script: &Path, input: &[u8]) -> Result<Markup, Error> {
    let mut child = isolated_command("node", directory)
        .arg(script)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| Error::other("renderer input unavailable"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| Error::other("renderer output unavailable"))?;
    stdin.write_all(input).await?;
    drop(stdin);
    let mut bytes = Vec::new();
    stdout
        .take(MAX_RENDER_RESPONSE + 1)
        .read_to_end(&mut bytes)
        .await?;
    if bytes.len() as u64 > MAX_RENDER_RESPONSE || !child.wait().await?.success() {
        return Err(Error::other("renderer output invalid"));
    }
    serde_json::from_slice(&bytes).map_err(Error::other)
}

fn isolated_command(name: &str, directory: &Path) -> Command {
    let mut command = Command::new(name);
    command
        .current_dir(directory)
        .env_clear()
        .env("HOME", directory)
        .env("TMPDIR", directory)
        .env("PATH", "/usr/local/bin:/usr/bin:/bin")
        .env("TZ", "UTC")
        .env("LANG", "C.UTF-8")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    command
}
