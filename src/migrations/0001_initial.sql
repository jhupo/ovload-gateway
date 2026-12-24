--
-- PostgreSQL database dump
--


-- Dumped from database version 17.12
-- Dumped by pg_dump version 17.12

SET statement_timeout = 0;
SET lock_timeout = 0;
SET idle_in_transaction_session_timeout = 0;
SET client_encoding = 'UTF8';
SET standard_conforming_strings = on;
SELECT pg_catalog.set_config('search_path', '', false);
SET check_function_bodies = false;
SET xmloption = content;
SET client_min_messages = warning;
SET row_security = off;

--
-- Name: account_platform(text); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.account_platform(kind text) RETURNS text
    LANGUAGE sql IMMUTABLE STRICT PARALLEL SAFE
    AS $$
 select case kind when 'openai_api' then 'openai' when 'xai_api' then 'xai' else kind end
$$;


--
-- Name: check_identity_challenge_notification(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.check_identity_challenge_notification() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
declare challenge uuid;
begin
  if tg_table_name='identity_lifecycle_challenges' then challenge:=new.id;
  else challenge:=new.challenge_id; end if;
  if not exists (
    select 1 from identity_lifecycle_challenges c join identity_notification_outbox o on o.challenge_id=c.id
    where c.id=challenge and c.expires_at=o.expires_at
      and ((c.consumed_at is null and o.state='pending') or (c.consumed_at is not null and o.state in ('cancelled','expired')))
  ) then raise exception 'identity challenge and encrypted notification must remain consistent'; end if;
  return null;
end;
$$;


--
-- Name: check_legal_pdf_publication(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.check_legal_pdf_publication() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
begin
    if not exists (
        select 1 from legal_document_releases r
        where r.id=new.release_id and r.published_xid=pg_current_xact_id()
    ) then raise exception 'legal PDFs must be written during release publication'; end if;
    return new;
end $$;


--
-- Name: check_legal_release_artifacts(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.check_legal_release_artifacts() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
begin
    if (select count(*) from legal_release_pdfs where release_id=new.id) <> 2 then
        raise exception 'legal releases require both language PDFs';
    end if;
    return new;
end $$;


--
-- Name: check_legal_set_membership(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.check_legal_set_membership() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
begin
    if not exists (select 1 from legal_consent_set_items where set_id=new.id) then
        raise exception 'legal consent sets must contain a release';
    end if;
    return new;
end $$;


--
-- Name: check_legal_set_membership_publication(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.check_legal_set_membership_publication() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
begin
    if not exists (
        select 1 from legal_consent_sets s join legal_documents d on d.slug=new.slug
        where s.id=new.set_id and s.published_xid=pg_current_xact_id()
        and d.current_release_id=new.release_id
    ) then raise exception 'legal consent requires a current release in the creation transaction'; end if;
    return new;
end $$;


--
-- Name: check_model_request_observation(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.check_model_request_observation() RETURNS trigger
    LANGUAGE plpgsql
    AS $_$
declare
  json_changed boolean := tg_op = 'INSERT' or old.request_observation_json is distinct from new.request_observation_json;
begin
  if json_changed then
    if model_request_observation_valid(new.request_observation_json) is not true then
      raise exception using errcode = '23514', constraint = 'model_requests_observation_shape_ck',
        message = 'request observation violates shape constraint', table = tg_table_name, schema = tg_table_schema;
    end if;
  end if;
  if json_changed then
    declare
      timings_upstream_response_ms bigint;
    begin
      timings_upstream_response_ms := (new.request_observation_json #>> '{timings,upstream,responseMs}')::bigint;
      if (timings_upstream_response_ms > 0) is false then
        raise exception using errcode = '23514', constraint = 'model_requests_upstream_duration_ck',
          message = 'request observation violates model_requests_upstream_duration_ck', table = tg_table_name, schema = tg_table_schema;
      end if;
    end;
  end if;
  if json_changed then
    if ((new.request_observation_json #>> '{request,configRevision}')::bigint > 0) is false then
      raise exception using errcode = '23514', constraint = 'model_requests_revision_attempt_ck', message = 'request observation violates model_requests_revision_attempt_ck', table = tg_table_name, schema = tg_table_schema;
    end if;
  end if;
  if json_changed then
    if ((new.request_observation_json #>> '{error,retryAfterMs}')::bigint is null or (new.request_observation_json #>> '{error,retryAfterMs}')::bigint >= 0) is false then
      raise exception using errcode = '23514', constraint = 'model_requests_status_ck', message = 'request observation violates model_requests_status_ck', table = tg_table_name, schema = tg_table_schema;
    end if;
  end if;
  if json_changed then
    declare
      transport_websocket_pool text;
    begin
      transport_websocket_pool := (new.request_observation_json #>> '{transport,websocketPool}');
      if (transport_websocket_pool is null or transport_websocket_pool in ('new', 'reuse')) is false then
        raise exception using errcode = '23514', constraint = 'model_requests_websocket_pool_ck',
          message = 'request observation violates model_requests_websocket_pool_ck', table = tg_table_name, schema = tg_table_schema;
      end if;
    end;
  end if;
  if json_changed then
    declare
      routing_group_names_snapshot jsonb;
      routing_scope text;
      routing_group_refs jsonb;
    begin
      routing_group_names_snapshot := (new.request_observation_json #> '{routing,groupNamesSnapshot}');
      routing_scope := (new.request_observation_json #>> '{routing,scope}');
      routing_group_refs := (new.request_observation_json #> '{routing,groupRefs}');
      if (jsonb_typeof(routing_group_names_snapshot) = 'array'
    and (
      (
        routing_scope in ('legacy_provider', 'all')
        and jsonb_array_length(routing_group_refs) = 0
        and jsonb_array_length(routing_group_names_snapshot) = 0
      )
      or (
        routing_scope = 'groups'
        and jsonb_array_length(routing_group_refs) > 0
        and not jsonb_path_exists(new.request_observation_json, '$.routing.groupRefs[*] ? (@ == null)')
        and jsonb_array_length(routing_group_names_snapshot)
          = jsonb_array_length(routing_group_refs)
      )
    )) is false then
        raise exception using errcode = '23514', constraint = 'model_requests_routing_group_names_ck',
          message = 'request observation violates model_requests_routing_group_names_ck', table = tg_table_name, schema = tg_table_schema;
      end if;
    end;
  end if;
  if json_changed then
    declare
      routing_scope text;
    begin
      routing_scope := (new.request_observation_json #>> '{routing,scope}');
      if (routing_scope in ('legacy_provider', 'all', 'groups')) is false then
        raise exception using errcode = '23514', constraint = 'model_requests_routing_scope_ck',
          message = 'request observation violates model_requests_routing_scope_ck', table = tg_table_name, schema = tg_table_schema;
      end if;
    end;
  end if;
  if json_changed then
    declare
      timings_local_transport_decision_wait_ms bigint;
      timings_local_connect_ms bigint;
      timings_local_headers_ms bigint;
      timings_local_first_event_ms bigint;
      timings_local_first_reasoning_ms bigint;
      timings_local_first_text_ms bigint;
      timings_local_first_token_ms bigint;
      timings_upstream_processing_ms bigint;
      timings_local_latency_ms bigint;
    begin
      timings_local_transport_decision_wait_ms := (new.request_observation_json #>> '{timings,local,transportDecisionWaitMs}')::bigint;
      timings_local_connect_ms := (new.request_observation_json #>> '{timings,local,connectMs}')::bigint;
      timings_local_headers_ms := (new.request_observation_json #>> '{timings,local,headersMs}')::bigint;
      timings_local_first_event_ms := (new.request_observation_json #>> '{timings,local,firstEventMs}')::bigint;
      timings_local_first_reasoning_ms := (new.request_observation_json #>> '{timings,local,firstReasoningMs}')::bigint;
      timings_local_first_text_ms := (new.request_observation_json #>> '{timings,local,firstTextMs}')::bigint;
      timings_local_first_token_ms := (new.request_observation_json #>> '{timings,local,firstTokenMs}')::bigint;
      timings_upstream_processing_ms := (new.request_observation_json #>> '{timings,upstream,processingMs}')::bigint;
      timings_local_latency_ms := (new.request_observation_json #>> '{timings,local,latencyMs}')::bigint;
      if ((timings_local_transport_decision_wait_ms is null or timings_local_transport_decision_wait_ms >= 0)
    and (timings_local_connect_ms is null or timings_local_connect_ms >= 0)
    and (timings_local_headers_ms is null or timings_local_headers_ms >= 0)
    and (timings_local_first_event_ms is null or timings_local_first_event_ms >= 0)
    and (timings_local_first_reasoning_ms is null or timings_local_first_reasoning_ms >= 0)
    and (timings_local_first_text_ms is null or timings_local_first_text_ms >= 0)
    and (timings_local_first_token_ms is null or timings_local_first_token_ms >= 0)
    and (timings_upstream_processing_ms is null or timings_upstream_processing_ms >= 0)
    and (timings_local_latency_ms is null or timings_local_latency_ms >= 0)
    and (
      timings_local_latency_ms is null
      or (
        (timings_local_transport_decision_wait_ms is null or timings_local_transport_decision_wait_ms <= timings_local_latency_ms)
        and (timings_local_connect_ms is null or timings_local_connect_ms <= timings_local_latency_ms)
        and (timings_local_headers_ms is null or timings_local_headers_ms <= timings_local_latency_ms)
        and (timings_local_first_event_ms is null or timings_local_first_event_ms <= timings_local_latency_ms)
        and (timings_local_first_reasoning_ms is null or timings_local_first_reasoning_ms <= timings_local_latency_ms)
        and (timings_local_first_text_ms is null or timings_local_first_text_ms <= timings_local_latency_ms)
        and (timings_local_first_token_ms is null or timings_local_first_token_ms <= timings_local_latency_ms)
      )
    )) is false then
        raise exception using errcode = '23514', constraint = 'model_requests_latency_ck',
          message = 'request observation violates model_requests_latency_ck', table = tg_table_name, schema = tg_table_schema;
      end if;
    end;
  end if;
  if json_changed then
    declare
      scheduling_admission_decision_ms bigint;
      scheduling_account_selection_wait_ms bigint;
      scheduling_capacity_used_slots bigint;
      scheduling_capacity_total_slots bigint;
    begin
      scheduling_admission_decision_ms := (new.request_observation_json #>> '{scheduling,admissionDecisionMs}')::bigint;
      scheduling_account_selection_wait_ms := (new.request_observation_json #>> '{scheduling,accountSelectionWaitMs}')::bigint;
      scheduling_capacity_used_slots := (new.request_observation_json #>> '{scheduling,capacityUsedSlots}')::bigint;
      scheduling_capacity_total_slots := (new.request_observation_json #>> '{scheduling,capacityTotalSlots}')::bigint;
      if ((scheduling_admission_decision_ms is null or scheduling_admission_decision_ms >= 0)
    and (scheduling_account_selection_wait_ms is null or scheduling_account_selection_wait_ms >= 0)
    and (
      (scheduling_capacity_used_slots is null and scheduling_capacity_total_slots is null)
      or (
        scheduling_capacity_used_slots >= 0
        and scheduling_capacity_total_slots > 0
        and scheduling_capacity_used_slots <= scheduling_capacity_total_slots
      )
    )) is false then
        raise exception using errcode = '23514', constraint = 'model_requests_runtime_pressure_ck',
          message = 'request observation violates model_requests_runtime_pressure_ck', table = tg_table_name, schema = tg_table_schema;
      end if;
    end;
  end if;
  if json_changed or old.continuation_requested is distinct from new.continuation_requested then
    if (((new.request_observation_json #>> '{continuation,previousResponseIdHash}') is null or (new.request_observation_json #>> '{continuation,previousResponseIdHash}') ~ '^[0-9a-f]{64}$') and (new.continuation_requested or (new.request_observation_json #>> '{continuation,previousResponseIdHash}') is null)) is false then
      raise exception using errcode = '23514', constraint = 'model_requests_continuation_hashes_ck', message = 'request observation violates model_requests_continuation_hashes_ck', table = tg_table_name, schema = tg_table_schema;
    end if;
  end if;
  if json_changed then
    declare
      continuation_unavailable_reason text;
    begin
      continuation_unavailable_reason := (new.request_observation_json #>> '{continuation,unavailableReason}');
      if (continuation_unavailable_reason is null
    or (
      octet_length(continuation_unavailable_reason) between 1 and 64
      and continuation_unavailable_reason ~ '^[a-z][a-z0-9_]*$'
    )) is false then
        raise exception using errcode = '23514', constraint = 'model_requests_continuation_reason_ck',
          message = 'request observation violates model_requests_continuation_reason_ck', table = tg_table_name, schema = tg_table_schema;
      end if;
    end;
  end if;
  if json_changed then
    declare
      transport_connection_id text;
      transport_connection_exit_reason text;
      transport_connection_age_ms bigint;
      transport_connection_idle_ms bigint;
    begin
      transport_connection_id := (new.request_observation_json #>> '{transport,connection,id}');
      transport_connection_exit_reason := (new.request_observation_json #>> '{transport,connection,exitReason}');
      transport_connection_age_ms := (new.request_observation_json #>> '{transport,connection,ageMs}')::bigint;
      transport_connection_idle_ms := (new.request_observation_json #>> '{transport,connection,idleMs}')::bigint;
      if ((
      transport_connection_id is null
      and transport_connection_exit_reason is null
      and transport_connection_age_ms is null
      and transport_connection_idle_ms is null
    )
    or (
      octet_length(transport_connection_id) between 1 and 128
      and transport_connection_id !~ '[[:cntrl:]]'
      and octet_length(transport_connection_exit_reason) between 1 and 64
      and transport_connection_exit_reason ~ '^[a-z][a-z0-9_]*$'
      and transport_connection_age_ms >= 0
      and transport_connection_idle_ms between 0 and transport_connection_age_ms
    )) is false then
        raise exception using errcode = '23514', constraint = 'model_requests_upstream_connection_ck',
          message = 'request observation violates model_requests_upstream_connection_ck', table = tg_table_name, schema = tg_table_schema;
      end if;
    end;
  end if;
  if json_changed or old.completed_at is distinct from new.completed_at or old.recovered_at is distinct from new.recovered_at or old.recovery_attempt_count is distinct from new.recovery_attempt_count or old.recovery_request_id is distinct from new.recovery_request_id then
    declare
      recovery_retry_delay_ms bigint;
      recovery_total_latency_ms bigint;
    begin
      recovery_retry_delay_ms := (new.request_observation_json #>> '{recovery,retryDelayMs}')::bigint;
      recovery_total_latency_ms := (new.request_observation_json #>> '{recovery,totalLatencyMs}')::bigint;
      if (new.recovery_attempt_count >= 0
    and (
      (
        new.recovered_at is null
        and new.recovery_request_id is null
        and recovery_retry_delay_ms is null
        and recovery_total_latency_ms is null
      )
      or (
        new.recovered_at is not null
        and new.recovered_at >= new.completed_at
        and new.recovery_request_id is not null
        and octet_length(new.recovery_request_id) between 1 and 128
        and new.recovery_attempt_count > 0
        and recovery_retry_delay_ms >= 0
        and recovery_total_latency_ms >= recovery_retry_delay_ms
      )
    )) is false then
        raise exception using errcode = '23514', constraint = 'model_requests_recovery_ck',
          message = 'request observation violates model_requests_recovery_ck', table = tg_table_name, schema = tg_table_schema;
      end if;
    end;
  end if;
  if json_changed then
    if (num_nonnulls(new.request_observation_json #>> '{scheduling,capacityUsedSlots}', new.request_observation_json #>> '{scheduling,capacityTotalSlots}') in (0, 2)
        and num_nonnulls(new.request_observation_json #>> '{transport,connection,id}', new.request_observation_json #>> '{transport,connection,exitReason}',
          new.request_observation_json #>> '{transport,connection,ageMs}', new.request_observation_json #>> '{transport,connection,idleMs}') in (0, 4)) is false then
        raise exception using errcode = '23514', constraint = 'model_requests_fact_completeness_ck',
          message = 'request observation violates model_requests_fact_completeness_ck', table = tg_table_name, schema = tg_table_schema;

    end if;
  end if;
  if json_changed or old.recovered_at is distinct from new.recovered_at or old.completed_at is distinct from new.completed_at then
    if (new.recovered_at is null or (new.completed_at is not null
        and new.request_observation_json #>> '{recovery,retryDelayMs}' is not null
        and new.request_observation_json #>> '{recovery,totalLatencyMs}' is not null)) is false then
        raise exception using errcode = '23514', constraint = 'model_requests_fact_completeness_ck',
          message = 'request observation violates model_requests_fact_completeness_ck', table = tg_table_name, schema = tg_table_schema;

    end if;
  end if;
  return null;
end;
$_$;


--
-- Name: check_retail_billing_receipt_components(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.check_retail_billing_receipt_components() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
declare
  reservation billing_reservations%rowtype;
  receipt billing_usage_receipts%rowtype;
  expected_count bigint;
  actual_count bigint;
  scaled_numerator numeric;
  rounded_scaled numeric;
  remainder numeric;
begin
  select * into reservation from billing_reservations
   where operation_id = new.operation_id and tenant_id = new.tenant_id;
  select * into receipt from billing_usage_receipts
   where operation_id = new.operation_id and tenant_id = new.tenant_id;
  if not found then
    raise exception 'retail components require their immutable usage receipt';
  end if;
  if reservation.state <> 'settled' or reservation.settled_usd <> receipt.customer_charge_usd then
    raise exception 'retail receipt must be posted by its settled reservation';
  end if;
  if jsonb_typeof(receipt.usage_facts -> 'quantities') is distinct from 'array'
    or octet_length(receipt.usage_facts::text) > 32768 then
    raise exception 'retail receipt requires bounded canonical usage quantities';
  end if;
  select count(*) into expected_count from retail_rates where rate_card_id = reservation.rate_card_id;
  select count(*), coalesce(sum(component.quantity * component.unit_rate_usd * 10000000000
      * case component.unit when 'per_1m_tokens' then 1 else 1000000 end), 0)
    into actual_count, scaled_numerator from billing_usage_components component
   where component.operation_id = new.operation_id and component.tenant_id = new.tenant_id;
  if expected_count not between 5 and 14 or actual_count <> expected_count
    or jsonb_array_length(receipt.usage_facts -> 'quantities') <> expected_count
    or exists (
      select 1 from retail_rates rate
       where rate.rate_card_id = reservation.rate_card_id and not exists (
         select 1 from billing_usage_components component
          where component.operation_id = new.operation_id and component.tenant_id = new.tenant_id
            and component.rate_id = rate.id and component.dimension = rate.dimension and component.unit = rate.unit
       )
    ) then
    raise exception 'retail receipt must contain every selected rate and usage dimension exactly once';
  end if;
  -- Every term uses a common million-token denominator before the single rounding.
  rounded_scaled := trunc(scaled_numerator / 1000000);
  remainder := mod(scaled_numerator, 1000000);
  if remainder > 500000 or remainder = 500000 and mod(rounded_scaled, 2) = 1 then
    rounded_scaled := rounded_scaled + 1;
  end if;
  if receipt.customer_charge_usd * 10000000000 <> rounded_scaled then
    raise exception 'retail receipt must equal the single half-even rounded component total';
  end if;
  return null;
end;
$$;


--
-- Name: check_retail_billing_reconciliation_consistency(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.check_retail_billing_reconciliation_consistency() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
declare
  reservation_state text;
  case_state text;
begin
  select state into reservation_state from billing_reservations
   where operation_id = new.operation_id and tenant_id = new.tenant_id;
  select state into case_state from billing_reconciliation_cases
   where operation_id = new.operation_id and tenant_id = new.tenant_id;
  if reservation_state = 'reconciliation_required' and case_state is distinct from 'open'
    or reservation_state in ('settled', 'released') and case_state = 'open'
    or case_state = 'open' and reservation_state <> 'reconciliation_required'
    or case_state = 'resolved' and reservation_state not in ('settled', 'released') then
    raise exception 'retail reconciliation case must match its reservation state';
  end if;
  return null;
end;
$$;


--
-- Name: check_retail_price_catalog_pointer(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.check_retail_price_catalog_pointer() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
declare
  pointer uuid;
  active_revision uuid;
begin
  select published_revision_id into pointer from retail_price_catalog where singleton;
  if not found then
    raise exception 'retail price catalog is unavailable';
  end if;
  select id into active_revision from retail_price_book_revisions
   where status = 'published' and checksum is not null and effective_at <= clock_timestamp();
  if pointer is distinct from active_revision then
    raise exception 'retail catalog pointer must match the effective published revision';
  end if;
  return null;
end;
$$;


--
-- Name: check_wallet_reservation_funds(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.check_wallet_reservation_funds() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
declare
  wallet_balance numeric(20,10);
  wallet_held numeric(20,10);
begin
  if tg_op = 'INSERT' then
    if new.state <> 'held' or new.reserved_usd <> new.initial_hold_usd
      or new.held_usd <> new.initial_hold_usd or new.settled_usd <> 0 or new.released_usd <> 0 then
      raise exception 'a wallet reservation must begin with its complete initial hold';
    end if;
    if new.subscription_id is not null then return new; end if;
    select balance_usd, held_usd into wallet_balance, wallet_held
      from identity_tenant_wallets where tenant_id = new.wallet_tenant_id for update;
    if not found or wallet_balance - wallet_held < new.initial_hold_usd then
      raise exception 'wallet has insufficient available funds';
    end if;
  elsif new.reserved_usd > old.reserved_usd then
    if new.subscription_id is not null then return new; end if;
    select balance_usd, held_usd into wallet_balance, wallet_held
      from identity_tenant_wallets where tenant_id = new.wallet_tenant_id for update;
    if not found or wallet_balance - wallet_held < new.reserved_usd - old.reserved_usd then
      raise exception 'wallet has insufficient available funds for the reservation extension';
    end if;
  end if;
  return new;
end
$$;


--
-- Name: commerce_credit_settlement(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.commerce_credit_settlement() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
begin
 if new.direction='credit' then perform commerce_settle_execution(new.tenant_id); end if;
 return new;
end $$;


--
-- Name: commerce_execution_admit(text); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.commerce_execution_admit(model_key text) RETURNS boolean
    LANGUAGE plpgsql
    AS $$
declare k client_api_keys; available numeric; subscription uuid;
begin
 select * into k from client_api_keys where id=model_key;
 if k.user_id is null then return true; end if;
 perform commerce_settle_execution(k.tenant_id);
 if exists(select 1 from commerce_execution_charges where tenant_id=k.tenant_id and state='pending') then return false; end if;
 subscription:=commerce_select_subscription(k.tenant_id,k.user_id,0.0000000001);
 if subscription is not null then return true; end if;
 select balance_usd-held_usd into available from identity_tenant_wallets where tenant_id=k.tenant_id;
 return coalesce(available>0,false);
end $$;


--
-- Name: commerce_order_number(timestamp with time zone, bigint); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.commerce_order_number(created_at timestamp with time zone, display_id bigint) RETURNS text
    LANGUAGE sql STABLE STRICT
    AS $$
    select 'ORD' || to_char(created_at at time zone 'UTC', 'YYYYMMDDHH24MISS')
        || lpad(display_id::text, greatest(4, length(display_id::text)), '0');
$$;


SET default_tablespace = '';

SET default_table_access_method = heap;

--
-- Name: commerce_subscriptions; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.commerce_subscriptions (
    id uuid NOT NULL,
    tenant_id uuid NOT NULL,
    user_id uuid NOT NULL,
    plan_id uuid NOT NULL,
    plan jsonb NOT NULL,
    starts_at timestamp with time zone DEFAULT now() NOT NULL,
    ends_at timestamp with time zone NOT NULL,
    revoked boolean DEFAULT false NOT NULL,
    notes text DEFAULT ''::text NOT NULL,
    revision bigint DEFAULT 1 NOT NULL,
    quota_generation bigint DEFAULT 1 NOT NULL,
    display_id bigint NOT NULL,
    CONSTRAINT commerce_subscriptions_check CHECK ((ends_at > starts_at))
);


--
-- Name: commerce_periods(public.commerce_subscriptions, timestamp with time zone); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.commerce_periods(s public.commerce_subscriptions, at_time timestamp with time zone) RETURNS jsonb
    LANGUAGE plpgsql STABLE
    AS $$
declare local_now timestamp; local_start timestamp; daily timestamp; weekly timestamp; monthly timestamp; months integer; offset_time interval;
begin
 local_now:=at_time at time zone (s.plan->>'timezone');
 local_start:=s.starts_at at time zone (s.plan->>'timezone');
 offset_time:=(s.plan->>'resetTime')::time-time '00:00';
 daily:=date_trunc('day',local_now-offset_time)+offset_time;
 weekly:=local_start+floor(extract(epoch from (local_now-local_start))/604800)*interval '7 days';
 months:=(extract(year from local_now)::int-extract(year from local_start)::int)*12+extract(month from local_now)::int-extract(month from local_start)::int;
 monthly:=local_start+make_interval(months=>months);
 if monthly>local_now then monthly:=local_start+make_interval(months=>months-1); end if;
 return jsonb_build_object('daily',daily,'weekly',weekly,'monthly',monthly);
end $$;


--
-- Name: commerce_record_execution(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.commerce_record_execution() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
declare k client_api_keys; s commerce_subscriptions; charge_id uuid;
begin
 if new.amount_usd=0 then return new; end if;
 select * into k from client_api_keys where id=new.client_api_key_id;
 if k.user_id is null then return new; end if;
 perform 1 from identity_tenant_wallets where tenant_id=k.tenant_id for update;
 insert into commerce_execution_charges(request_id,key_id,tenant_id,user_id,amount_usd,completed_at)
 values(new.request_id,k.id,k.tenant_id,k.user_id,new.amount_usd,new.completed_at)
 on conflict(request_id) do nothing returning id into charge_id;
 if charge_id is null then return new; end if;
 for s in select * from commerce_subscriptions where tenant_id=k.tenant_id and user_id=k.user_id
  and not revoked and starts_at<=new.completed_at and ends_at>now() order by ends_at,id for update loop
  -- A delayed receipt cannot consume a different day's/week's/month's allowance.
  if commerce_periods(s,new.completed_at)=commerce_periods(s,now()) and commerce_subscription_available(s,new.amount_usd) then
   update commerce_execution_charges set state='subscription',subscription_id=s.id,
    subscription_generation=s.quota_generation,subscription_periods=commerce_periods(s,new.completed_at) where id=charge_id;
   exit;
  end if;
 end loop;
 perform commerce_settle_execution(k.tenant_id);
 return new;
end $$;


--
-- Name: commerce_select_subscription(uuid, uuid, numeric); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.commerce_select_subscription(tenant uuid, customer uuid, amount numeric) RETURNS uuid
    LANGUAGE plpgsql
    AS $$
declare s commerce_subscriptions;
begin
 perform 1 from identity_tenant_wallets where tenant_id=tenant for update;
 for s in select * from commerce_subscriptions where tenant_id=tenant and user_id=customer and not revoked
   and starts_at<=now() and ends_at>now() order by ends_at,id for update loop
  if commerce_subscription_available(s,amount) then return s.id; end if;
 end loop;
 return null;
end $$;


--
-- Name: commerce_settle_execution(uuid); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.commerce_settle_execution(tenant uuid) RETURNS void
    LANGUAGE plpgsql
    AS $$
declare c commerce_execution_charges; available numeric;
begin
 perform 1 from identity_tenant_wallets where tenant_id=tenant for update;
 for c in select * from commerce_execution_charges where tenant_id=tenant and state='pending'
  order by completed_at,id for update loop
  select balance_usd-held_usd into available from identity_tenant_wallets where tenant_id=tenant;
  if available<c.amount_usd then return; end if;
  update commerce_execution_charges set state='wallet' where id=c.id;
  insert into wallet_ledger_entries(id,tenant_id,direction,entry_kind,amount_usd,source_id,idempotency_key)
   values(gen_random_uuid(),tenant,'debit','execution_usage',c.amount_usd,c.id,'execution:'||c.request_id);
 end loop;
end $$;


--
-- Name: commerce_subscription_available(public.commerce_subscriptions, numeric); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.commerce_subscription_available(s public.commerce_subscriptions, amount numeric) RETURNS boolean
    LANGUAGE plpgsql STABLE
    AS $$
declare period text; used numeric; held numeric;
begin
 foreach period in array array['daily','weekly','monthly'] loop
  if not (s.plan->'unlimited'->>period)::boolean then
   used:=commerce_subscription_used(s.id,period);
   -- Outstanding requests retain their reservation across resets and period boundaries.
   select coalesce(sum(held_usd),0) into held from billing_reservations where subscription_id=s.id;
   if used+held+amount>(s.plan->>(period||'Cents'))::numeric/100 then return false; end if;
  end if;
 end loop;
 return true;
end $$;


--
-- Name: commerce_subscription_used(uuid, text); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.commerce_subscription_used(subscription uuid, period text) RETURNS numeric
    LANGUAGE sql STABLE
    AS $$
 select coalesce((select sum(r.settled_usd) from billing_reservations r
  where r.subscription_id=s.id and r.subscription_generation=s.quota_generation
  and r.subscription_periods->>period=commerce_periods(s,now())->>period),0)
 +coalesce((select sum(c.amount_usd) from commerce_execution_charges c
  where c.subscription_id=s.id and c.subscription_generation=s.quota_generation
  and c.subscription_periods->>period=commerce_periods(s,now())->>period),0)
 from commerce_subscriptions s where s.id=subscription
$$;


--
-- Name: create_referral_account(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.create_referral_account() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
begin insert into referral_accounts values(new.id,upper(substr(replace(new.id::text,'-',''),1,24))); return new; end $$;


--
-- Name: enforce_billing_dispatch_evidence_open(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.enforce_billing_dispatch_evidence_open() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
declare
  reservation_state text;
begin
  select state into reservation_state
    from billing_reservations
   where operation_id = new.operation_id and tenant_id = new.tenant_id
   for update;
  if reservation_state not in ('held', 'reconciliation_required') then
    raise exception 'dispatch evidence cannot change after billing operation closure';
  end if;
  return new;
end
$$;


--
-- Name: enforce_billing_reconciliation_transition(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.enforce_billing_reconciliation_transition() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
begin
  if tg_op = 'DELETE' then
    raise exception 'billing reconciliation cases cannot be deleted';
  end if;
  if old.id is distinct from new.id or old.operation_id is distinct from new.operation_id
    or old.tenant_id is distinct from new.tenant_id or old.reason is distinct from new.reason
    or old.opened_at is distinct from new.opened_at or new.held_usd > old.held_usd
    or (old.known_charge_usd is not null and
      (new.known_charge_usd is null or new.known_charge_usd <> old.known_charge_usd))
    or (old.unresolved_usd is not null and
      (new.unresolved_usd is null or new.unresolved_usd > old.unresolved_usd)) then
    raise exception 'billing reconciliation facts are monotonic and operation-scoped';
  end if;
  if old.state = 'resolved' or old.state <> 'open' or new.state not in ('open', 'resolved') then
    raise exception 'billing reconciliation resolution is terminal';
  end if;
  return new;
end;
$$;


--
-- Name: enforce_billing_reservation_final_evidence(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.enforce_billing_reservation_final_evidence() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
declare
  receipt billing_usage_receipts%rowtype;
  has_unresolved_attempt boolean;
  has_non_not_sent_attempt boolean;
  usage_debit_amount numeric(20,10);
begin
  if new.state not in ('settled', 'released') then
    return new;
  end if;
  select exists (
    select 1 from billing_dispatch_intents intent
     where intent.operation_id = new.operation_id
       and coalesce((select evidence.outcome from billing_dispatch_evidence evidence
                      where evidence.operation_id = intent.operation_id
                        and evidence.attempt_number = intent.attempt_number
                      order by evidence.evidence_sequence desc limit 1), 'ambiguous') = 'ambiguous'
  ) into has_unresolved_attempt;
  if has_unresolved_attempt then
    raise exception 'billing operation cannot close with an unresolved dispatch attempt';
  end if;
  if new.state = 'released' then
    select exists (
      select 1 from billing_dispatch_intents intent
       where intent.operation_id = new.operation_id
         and coalesce((select evidence.outcome from billing_dispatch_evidence evidence
                        where evidence.operation_id = intent.operation_id
                          and evidence.attempt_number = intent.attempt_number
                        order by evidence.evidence_sequence desc limit 1), '') <> 'not_sent'
    ) into has_non_not_sent_attempt;
    if has_non_not_sent_attempt then
      raise exception 'billing reservation may be released only when every attempt is proven not sent';
    end if;
    if exists (select 1 from billing_usage_receipts where operation_id = new.operation_id)
      or exists (select 1 from wallet_ledger_entries where operation_id = new.operation_id and entry_kind = 'customer_usage') then
      raise exception 'a billed operation cannot be released';
    end if;
    if exists(select 1 from commerce_subscription_charges where operation_id=new.operation_id) then raise exception 'billed subscription cannot be released'; end if;
    return new;
  end if;

  select * into receipt from billing_usage_receipts
   where operation_id = new.operation_id and tenant_id = new.tenant_id;
  if not found
    or receipt.customer_charge_usd <> new.settled_usd
    or receipt.price_revision_id <> new.price_revision_id
    or receipt.dispatch_certainty <> 'sent' then
    raise exception 'settled reservation requires a matching usage receipt';
  end if;
  if new.subscription_id is not null then
    if exists(select 1 from wallet_ledger_entries where operation_id=new.operation_id and entry_kind='customer_usage') then raise exception 'subscription cannot debit wallet'; end if;
    if new.settled_usd>0 and not exists(select 1 from commerce_subscription_charges where operation_id=new.operation_id and subscription_id=new.subscription_id and tenant_id=new.tenant_id and amount_usd=new.settled_usd) then raise exception 'missing subscription charge'; end if;
    if new.settled_usd=0 and exists(select 1 from commerce_subscription_charges where operation_id=new.operation_id) then raise exception 'zero subscription charge'; end if;
    return new;
  end if;
  if new.settled_usd = 0 then
    if exists (select 1 from wallet_ledger_entries where operation_id = new.operation_id and entry_kind = 'customer_usage') then
      raise exception 'zero customer charge cannot create a wallet debit';
    end if;
  else
    select amount_usd into usage_debit_amount from wallet_ledger_entries
     where operation_id = new.operation_id and tenant_id = new.tenant_id and entry_kind = 'customer_usage';
    if not found or usage_debit_amount <> new.settled_usd then
      raise exception 'wallet debit must match the settled customer usage receipt';
    end if;
  end if;
  return new;
end
$$;


--
-- Name: enforce_billing_reservation_price(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.enforce_billing_reservation_price() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
declare
  revision_status text;
  selected_effective_at timestamptz;
  latest_charge numeric(20,10);
  card retail_rate_cards%rowtype;
begin
  if tg_op <> 'INSERT' then
    return new;
  end if;
  new.created_at := clock_timestamp();
  new.updated_at := new.created_at;
  perform 1 from identity_tenant_wallets
   where tenant_id = new.wallet_tenant_id for update;
  if not found then
    raise exception 'tenant wallet is unavailable';
  end if;
  select revision.status, revision.effective_at into revision_status, selected_effective_at
    from retail_price_book_revisions revision
   where revision.id = new.price_revision_id for share;
  if not found or revision_status not in ('published', 'retired') or selected_effective_at > new.created_at then
    raise exception 'billing reservation requires an effective published retail price revision';
  end if;
  select * into card from retail_rate_cards
   where id = new.rate_card_id and revision_id = new.price_revision_id;
  if not found or card.public_model_id <> new.requested_public_model_id
    or card.service_tier <> new.service_tier
    or card.account_group_id is not null and card.account_group_id <> new.account_group_id
    or card.context_min_tokens <> 0 or card.context_max_tokens is not null then
    raise exception 'billing reservation price card does not cover the requested model, group, tier, and complete context band';
  end if;
  select settled_usd into latest_charge from billing_reservations
   where tenant_id = new.tenant_id
     and model_key_id = new.model_key_id
     and wallet_tenant_id = new.wallet_tenant_id
     and account_group_id = new.account_group_id
     and requested_public_model_id = new.requested_public_model_id
     and service_tier = new.service_tier
     and state = 'settled'
     and settled_usd > 0
   order by settled_at desc, operation_id desc
   limit 1;
  if coalesce(latest_charge, 0) <> new.latest_settled_charge_usd then
    raise exception 'reservation sizing amount must match the latest settled customer charge';
  end if;
  return new;
end
$$;


--
-- Name: enforce_billing_reservation_transition(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.enforce_billing_reservation_transition() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
declare
  wallet_balance numeric(20,10);
  wallet_held numeric(20,10);
begin
  if tg_op = 'DELETE' then
    raise exception 'billing reservations cannot be deleted';
  end if;
  new.updated_at := clock_timestamp();
  if new.state in ('settled', 'released') and old.state not in ('settled', 'released') then
    new.settled_at := new.updated_at;
  end if;
  if old.operation_id is distinct from new.operation_id
    or old.tenant_id is distinct from new.tenant_id
    or old.user_id is distinct from new.user_id
    or old.model_key_id is distinct from new.model_key_id
    or old.account_group_id is distinct from new.account_group_id
    or old.wallet_tenant_id is distinct from new.wallet_tenant_id
    or old.requested_public_model_id is distinct from new.requested_public_model_id
    or old.service_tier is distinct from new.service_tier
    or old.price_revision_id is distinct from new.price_revision_id
    or old.rate_card_id is distinct from new.rate_card_id
    or old.quote_usd is distinct from new.quote_usd
    or old.latest_settled_charge_usd is distinct from new.latest_settled_charge_usd
    or old.initial_hold_usd is distinct from new.initial_hold_usd
    or old.effective_multiplier_bps is distinct from new.effective_multiplier_bps
    or old.input_token_bound is distinct from new.input_token_bound
    or old.output_token_bound is distinct from new.output_token_bound
    or old.quote_bounds is distinct from new.quote_bounds
    or old.frozen_price_snapshot is distinct from new.frozen_price_snapshot
    or old.created_at is distinct from new.created_at then
    raise exception 'billing reservation identity and quote are immutable';
  end if;
  if old.state in ('settled', 'released')
    or not (
      (old.state = 'held' and new.state in ('held', 'settled', 'released', 'reconciliation_required'))
      or (old.state = 'reconciliation_required' and new.state in ('reconciliation_required', 'settled', 'released'))
    ) then
    raise exception 'invalid or terminal billing reservation transition';
  end if;
  if new.updated_at < old.updated_at
    or new.reserved_usd < old.reserved_usd
    or new.settled_usd < old.settled_usd
    or new.released_usd < old.released_usd then
    raise exception 'billing reservation amounts and timestamps are monotonic';
  end if;
  if new.reserved_usd > old.reserved_usd then
    if new.reserved_usd - old.reserved_usd <> new.held_usd - old.held_usd
      or new.settled_usd <> old.settled_usd
      or new.released_usd <> old.released_usd then
      raise exception 'reservation extensions must increase the hold by the same amount';
    end if;
    select balance_usd, held_usd into wallet_balance, wallet_held
      from identity_tenant_wallets where tenant_id = old.wallet_tenant_id for update;
    if not found or wallet_balance - wallet_held < new.held_usd - old.held_usd then
      raise exception 'wallet cannot fund the reservation extension';
    end if;
  end if;
  if new.state in ('held', 'reconciliation_required') then
    if new.settled_usd <> old.settled_usd or new.released_usd <> old.released_usd
      or new.held_usd <> old.held_usd + (new.reserved_usd - old.reserved_usd) then
      raise exception 'open reservations may only retain or extend their hold';
    end if;
  elsif new.state = 'settled' then
    if new.reserved_usd <> old.reserved_usd or new.held_usd <> 0
      or new.settled_usd - old.settled_usd + new.released_usd - old.released_usd <> old.held_usd then
      raise exception 'settlement must consume or release the complete remaining hold';
    end if;
  elsif new.state = 'released' then
    if new.reserved_usd <> old.reserved_usd or new.settled_usd <> 0
      or new.held_usd <> 0 or new.released_usd - old.released_usd <> old.held_usd then
      raise exception 'release must return the complete remaining hold';
    end if;
  end if;
  return new;
end
$$;


--
-- Name: enforce_billing_usage_evidence_open(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.enforce_billing_usage_evidence_open() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
declare
  reservation_state text;
begin
  select state into reservation_state
    from billing_reservations
   where operation_id = new.operation_id and tenant_id = new.tenant_id
   for update;
  if reservation_state not in ('held', 'reconciliation_required') then
    raise exception 'usage evidence cannot be added after billing operation closure';
  end if;
  return new;
end
$$;


--
-- Name: enforce_billing_usage_receipt_evidence(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.enforce_billing_usage_receipt_evidence() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
declare
  reservation billing_reservations%rowtype;
  evidence billing_usage_evidence%rowtype;
  has_sent_attempt boolean;
  has_unknown_attempt boolean;
begin
  select * into reservation from billing_reservations
   where operation_id = new.operation_id and tenant_id = new.tenant_id
   for update;
  if not found or reservation.state not in ('held', 'reconciliation_required') then
    raise exception 'usage receipt requires an open billing reservation';
  end if;
  if new.price_revision_id <> reservation.price_revision_id
    or new.frozen_price_snapshot <> reservation.frozen_price_snapshot then
    raise exception 'usage receipt must retain the reservation price snapshot';
  end if;
  select * into evidence from billing_usage_evidence
   where operation_id = new.operation_id
     and tenant_id = new.tenant_id
     and evidence_sequence = new.usage_evidence_sequence;
  if not found or not evidence.complete
    or evidence.authority <> new.authority
    or evidence.usage_facts <> new.usage_facts then
    raise exception 'usage receipt requires matching complete authoritative evidence';
  end if;
  if new.dispatch_certainty <> 'sent' then
    raise exception 'customer usage receipt requires confirmed dispatch';
  end if;
  select exists (
    select 1 from billing_dispatch_intents intent
     where intent.operation_id = new.operation_id
       and (select evidence.outcome from billing_dispatch_evidence evidence
             where evidence.operation_id = intent.operation_id
               and evidence.attempt_number = intent.attempt_number
             order by evidence.evidence_sequence desc limit 1) = 'sent'
  ), exists (
    select 1 from billing_dispatch_intents intent
     where intent.operation_id = new.operation_id
       and coalesce((select evidence.outcome from billing_dispatch_evidence evidence
                      where evidence.operation_id = intent.operation_id
                        and evidence.attempt_number = intent.attempt_number
                      order by evidence.evidence_sequence desc limit 1), 'ambiguous') = 'ambiguous'
  ) into has_sent_attempt, has_unknown_attempt;
  if not has_sent_attempt or has_unknown_attempt then
    raise exception 'usage receipt requires resolved evidence for every dispatch attempt';
  end if;
  return new;
end
$$;


--
-- Name: enforce_model_key_bindings(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.enforce_model_key_bindings() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
begin
  if tg_op='DELETE' then
    raise exception 'model keys must be revoked; retained history cannot be deleted';
  end if;
  if old.key_digest is distinct from new.key_digest
    or old.key_prefix is distinct from new.key_prefix
    or old.supersedes_key_id is distinct from new.supersedes_key_id
    or (old.tenant_id is not null and (
      old.tenant_id is distinct from new.tenant_id
      or old.user_id is distinct from new.user_id
      or old.account_group_id is distinct from new.account_group_id
      or old.wallet_tenant_id is distinct from new.wallet_tenant_id))
    or (old.revoked_at is not null and old.revoked_at is distinct from new.revoked_at) then
    raise exception 'model-key credential, ownership and revocation bindings are immutable';
  end if;
  return new;
end
$$;


--
-- Name: enforce_retail_price_book_draft(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.enforce_retail_price_book_draft() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
declare
  revision_id uuid;
  revision_status text;
  content_digest bytea;
begin
  if tg_op = 'UPDATE' then
    if old.id is distinct from new.id or old.revision_id is distinct from new.revision_id then
      raise exception 'retail child identity and revision are immutable';
    end if;
  end if;
  if tg_op = 'DELETE' then
    revision_id := old.revision_id;
  else
    revision_id := new.revision_id;
  end if;
  select revision.status, revision.checksum into revision_status, content_digest
    from retail_price_book_revisions revision where revision.id = revision_id for share;
  if not found or revision_status <> 'draft' or content_digest is not null then
    raise exception 'retail document content is immutable after sealing';
  end if;
  if tg_op = 'DELETE' then
    return old;
  end if;
  return new;
end;
$$;


--
-- Name: enforce_retail_price_revision_transition(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.enforce_retail_price_revision_transition() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
begin
  if tg_op = 'DELETE' then
    raise exception 'retail price book revisions cannot be deleted';
  end if;
  if old.id is distinct from new.id
    or old.revision_no is distinct from new.revision_no
    or old.created_by is distinct from new.created_by
    or old.created_at is distinct from new.created_at then
    raise exception 'retail price book revision identity is immutable';
  end if;
  if old.status = 'draft' and new.status in ('draft', 'published') then
    if new.updated_at < old.updated_at then
      raise exception 'retail price book update time cannot move backwards';
    end if;
    if new.status = 'published' then
      if not exists (select 1 from retail_rate_cards where revision_id = old.id) then
        raise exception 'a retail price book must contain at least one complete rate card';
      end if;
      if exists (
        select 1
          from retail_rate_cards card
         where card.revision_id = old.id
           and not (
             exists (select 1 from retail_rates rate where rate.rate_card_id = card.id and rate.dimension = 'input_tokens')
             and exists (select 1 from retail_rates rate where rate.rate_card_id = card.id and rate.dimension = 'cache_read_tokens')
             and exists (select 1 from retail_rates rate where rate.rate_card_id = card.id and rate.dimension = 'cache_write_tokens_5m')
             and exists (select 1 from retail_rates rate where rate.rate_card_id = card.id and rate.dimension = 'cache_write_tokens_1h')
             and exists (select 1 from retail_rates rate where rate.rate_card_id = card.id and rate.dimension = 'output_tokens')
           )
      ) then
        raise exception 'every retail rate card must explicitly price or mark free all text billing dimensions';
      end if;
      if exists (
        select 1
          from retail_rate_cards first_card
          join retail_rate_cards second_card
            on second_card.revision_id = first_card.revision_id
           and second_card.id <> first_card.id
           and coalesce(second_card.account_group_id, '') = coalesce(first_card.account_group_id, '')
           and second_card.public_model_id = first_card.public_model_id
           and second_card.service_tier = first_card.service_tier
           and second_card.time_band_id = first_card.time_band_id
           and first_card.context_min_tokens < coalesce(second_card.context_max_tokens, 9223372036854775807)
           and second_card.context_min_tokens < coalesce(first_card.context_max_tokens, 9223372036854775807)
         where first_card.revision_id = old.id
      ) then
        raise exception 'retail context bands cannot overlap within a model, group, service tier, and time band';
      end if;
    end if;
    return new;
  end if;
  if old.status = 'published' and new.status = 'retired'
    and old.effective_at = new.effective_at
    and old.published_by = new.published_by
    and old.checksum = new.checksum
    and old.published_at = new.published_at
    and new.retired_at is not null
    and new.updated_at >= old.updated_at then
    return new;
  end if;
  raise exception 'published retail price books are immutable and retirement is terminal';
end
$$;


--
-- Name: enforce_retail_rate_draft(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.enforce_retail_rate_draft() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
declare
  selected_card_id uuid;
  revision_status text;
  content_digest bytea;
begin
  if tg_op = 'UPDATE' then
    if old.id is distinct from new.id or old.rate_card_id is distinct from new.rate_card_id then
      raise exception 'retail rate identity and card are immutable';
    end if;
  end if;
  if tg_op = 'DELETE' then
    selected_card_id := old.rate_card_id;
  else
    selected_card_id := new.rate_card_id;
  end if;
  select revision.status, revision.checksum into revision_status, content_digest
    from retail_rate_cards card
    join retail_price_book_revisions revision on revision.id = card.revision_id
   where card.id = selected_card_id for share of card, revision;
  if not found or revision_status <> 'draft' or content_digest is not null then
    raise exception 'retail rates are immutable after document sealing';
  end if;
  if tg_op = 'DELETE' then
    return old;
  end if;
  return new;
end;
$$;


--
-- Name: enforce_wallet_credit_command_session(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.enforce_wallet_credit_command_session() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
declare
  session_active boolean;
begin
  select session.revoked_at is null
       and session.expires_at > clock_timestamp()
       and session.authority_generation = principal.revision
       and principal.status = 'active'
    into session_active
    from identity_sessions session
    join identity_management_principals principal on principal.id = session.principal_id
     where session.id = new.session_id
       and session.principal_id = new.actor_principal_id
       and session.audience = 'management'
   for update of session, principal;
  if session_active is distinct from true then
    raise exception 'wallet credit command requires an active management session';
  end if;
  return new;
end
$$;


--
-- Name: enforce_wallet_credit_grant(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.enforce_wallet_credit_grant() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
declare
  command wallet_credit_commands%rowtype;
  ledger wallet_ledger_entries%rowtype;
  wallet_balance numeric(20,10);
  wallet_held numeric(20,10);
begin
  select * into command from wallet_credit_commands
   where id = new.command_id and tenant_id = new.tenant_id;
  if not found then
    raise exception 'wallet grant requires a durable operator credit command';
  end if;
  select * into ledger from wallet_ledger_entries
   where id = new.ledger_entry_id and tenant_id = new.tenant_id;
  if not found or ledger.entry_kind <> 'operator_credit'
    or ledger.direction <> 'credit' or ledger.source_id <> command.id
    or ledger.amount_usd <> new.amount_usd then
    raise exception 'wallet grant must match its operator credit ledger entry';
  end if;
  select balance_usd, held_usd into wallet_balance, wallet_held
    from identity_tenant_wallets where tenant_id = new.tenant_id for share;
  if not found or wallet_balance <> new.balance_after_usd
    or wallet_held <> new.held_after_usd then
    raise exception 'wallet grant balance snapshot must match the projected wallet';
  end if;
  return new;
end
$$;


--
-- Name: enforce_wallet_ledger_entry(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.enforce_wallet_ledger_entry() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
declare
  current_balance numeric(20,10);
  receipt billing_usage_receipts%rowtype;
  reservation billing_reservations%rowtype;
begin
  if new.entry_kind = 'operator_credit' then
    if not exists (
      select 1 from wallet_credit_commands credit_command
       where credit_command.id = new.source_id and credit_command.tenant_id = new.tenant_id
    ) then
      raise exception 'operator wallet credit must reference an idempotent credit command';
    end if;
  elsif new.entry_kind = 'migration_opening' then
    raise exception 'opening ledger balances may only be written by migration 0037';
  elsif new.entry_kind = 'customer_usage' then
    select * into receipt from billing_usage_receipts
     where operation_id = new.operation_id and tenant_id = new.tenant_id;
    if not found then
      raise exception 'customer wallet debit must match a usage receipt';
    end if;
    select * into reservation from billing_reservations
     where operation_id = new.operation_id and tenant_id = new.tenant_id;
    if reservation.subscription_id is not null then raise exception 'subscription usage is not a wallet debit'; end if;
    if not found or receipt.customer_charge_usd <> new.amount_usd
      or reservation.state <> 'settled' or reservation.settled_usd <> new.amount_usd then
      raise exception 'customer wallet debit must match its settled usage receipt';
    end if;
  end if;
  select balance_usd into current_balance from identity_tenant_wallets
   where tenant_id = new.tenant_id for update;
  if not found then
    raise exception 'tenant wallet is unavailable';
  end if;
  if new.direction = 'debit' and current_balance < new.amount_usd then
    raise exception 'wallet ledger debit exceeds settled balance';
  end if;
  update identity_tenant_wallets
     set balance_usd = case new.direction
       when 'credit' then balance_usd + new.amount_usd
       else balance_usd - new.amount_usd
     end,
     revision = revision + 1,
     updated_at = clock_timestamp()
   where tenant_id = new.tenant_id;
  return new;
end
$$;


--
-- Name: enqueue_request_analytics(text); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.enqueue_request_analytics(request_ref text) RETURNS void
    LANGUAGE sql
    AS $$
    insert into request_analytics_pending_requests(request_id)
    select request_ref where request_ref is not null
    on conflict (request_id) do update
    set change_version = nextval('request_analytics_change_version')
$$;


--
-- Name: execution_charge_final_evidence(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.execution_charge_final_evidence() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
begin
 if new.state='wallet' and not exists(select 1 from wallet_ledger_entries where source_id=new.id
  and entry_kind='execution_usage' and tenant_id=new.tenant_id and amount_usd=new.amount_usd) then
  raise exception 'execution charge requires a matching wallet debit';
 end if;
 return new;
end $$;


--
-- Name: fill_commerce_order_number(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.fill_commerce_order_number() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
begin
    if new.order_number is null then
        new.order_number := commerce_order_number(coalesce(new.created_at, clock_timestamp()), new.display_id);
    end if;
    return new;
end;
$$;


--
-- Name: finish_model_request_lease(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.finish_model_request_lease() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
declare
  expires_at timestamptz;
begin
  if old.outcome = 'running' and new.outcome <> 'running' then
    select lease_expires_at into expires_at from model_request_leases
      where request_id = new.id for update;
    new.recovery_lease_expires_at := coalesce(expires_at, old.recovery_lease_expires_at, old.started_at);
    delete from model_request_leases where request_id = new.id;
  end if;
  return new;
end;
$$;


--
-- Name: guard_backup_storage_enabled(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.guard_backup_storage_enabled() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
begin
 if tg_table_name='backup_records' then
   perform 1 from backup_settings where id=1 and storage_enabled for update;
   if not found then raise exception 'backup storage is disabled'; end if;
 elsif new.schedule_enabled and not new.storage_enabled then raise exception 'backup storage is disabled';
 end if;
 return new;
end $$;


--
-- Name: guard_commerce_ledger(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.guard_commerce_ledger() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
begin
 if new.entry_kind='redemption_credit' and not exists(
   select 1 from commerce_redemptions r join commerce_codes c on c.id=r.code_id
   where r.id=new.source_id and r.tenant_id=new.tenant_id and c.kind='balance' and c.value::numeric/100=new.amount_usd
 ) then raise exception 'invalid redemption evidence'; end if;
 if new.entry_kind='subscription_purchase' and not exists(
   select 1 from commerce_purchases where id=new.source_id and tenant_id=new.tenant_id and amount_usd=new.amount_usd
 ) then raise exception 'invalid subscription purchase evidence'; end if;
 return new;
end $$;


--
-- Name: guard_engagement_credit(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.guard_engagement_credit() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
begin
 if new.entry_kind='referral_transfer' and not exists(select 1 from referral_transfers where id=new.source_id and tenant_id=new.tenant_id and amount_usd=new.amount_usd) then raise exception 'invalid referral transfer'; end if;
 if new.entry_kind='lottery_reward' and not exists(select 1 from lottery_winners w join lottery_rounds r on r.id=w.round_id where w.id=new.source_id and w.tenant_id=new.tenant_id and w.reward_usd=new.amount_usd and r.status='drawn' and w.reward_usd=r.reward_cents::numeric/100) then raise exception 'invalid lottery reward'; end if;
 return new;
end $$;


--
-- Name: guard_execution_charge(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.guard_execution_charge() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
begin
 if tg_op='DELETE' then raise exception 'execution charge evidence is immutable'; end if;
 if old.state<>'pending' or new.state='pending' or old.id<>new.id or old.request_id<>new.request_id
  or old.key_id<>new.key_id or old.tenant_id<>new.tenant_id or old.user_id<>new.user_id
  or old.amount_usd<>new.amount_usd or old.completed_at<>new.completed_at then
  raise exception 'execution charge evidence is immutable';
 end if;
 return new;
end $$;


--
-- Name: guard_execution_ledger(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.guard_execution_ledger() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
begin
 if new.entry_kind='execution_usage' then
  if not exists(select 1 from commerce_execution_charges where id=new.source_id
   and tenant_id=new.tenant_id and amount_usd=new.amount_usd and state='wallet') then
   raise exception 'execution debit requires matching charge evidence';
  end if;
 elsif new.direction='debit' and exists(select 1 from commerce_execution_charges
  where tenant_id=new.tenant_id and state='pending') then
  raise exception 'payable execution usage must be settled first';
 end if;
 return new;
end $$;


--
-- Name: guard_group_platform(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.guard_group_platform() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
declare selected text; provider text;
begin
 if tg_table_name='account_groups' then
  if new.platform is not null and exists(select 1 from account_group_accounts m join provider_accounts a on a.id=m.provider_account_id where m.account_group_id=new.id and account_platform(a.provider_kind)<>account_platform(new.platform)) then raise exception 'group platform conflicts with existing accounts' using errcode='23514'; end if;
 elsif tg_table_name='account_group_accounts' then
  select platform into selected from account_groups where id=new.account_group_id for share;
  select provider_kind into provider from provider_accounts where id=new.provider_account_id;
  if selected is not null and account_platform(selected)<>account_platform(provider) then raise exception 'account platform does not match group' using errcode='23514'; end if;
 elsif exists(select 1 from account_group_accounts m join account_groups g on g.id=m.account_group_id where m.provider_account_id=new.id and g.platform is not null and account_platform(g.platform)<>account_platform(new.provider_kind)) then raise exception 'account platform does not match group' using errcode='23514';
 end if;
 return new;
end $$;


--
-- Name: guard_identity_lifecycle_challenge(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.guard_identity_lifecycle_challenge() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
begin
  if tg_op='DELETE' then
    raise exception 'identity challenges retain their immutable evidence';
  end if;
  if old.id is distinct from new.id or old.purpose is distinct from new.purpose
    or old.token_digest is distinct from new.token_digest or old.email_digest is distinct from new.email_digest
    or old.tenant_id is distinct from new.tenant_id or old.user_id is distinct from new.user_id
    or old.authority_generation is distinct from new.authority_generation
    or old.encrypted_payload is distinct from new.encrypted_payload
    or old.created_at is distinct from new.created_at or old.expires_at is distinct from new.expires_at
    or old.consumed_at is not null or new.consumed_at is null then
    raise exception 'identity challenges may only be consumed once';
  end if;
  return new;
end;
$$;


--
-- Name: guard_identity_lifecycle_challenge_insert(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.guard_identity_lifecycle_challenge_insert() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
begin
  perform 1 from identity_registration_policy where singleton for update;
  if new.consumed_at is not null
    or (select count(*) from identity_lifecycle_challenges where consumed_at is null)>=1000 then
    raise exception 'identity challenge capacity exhausted or invalid initial state';
  end if;
  return new;
end;
$$;


--
-- Name: guard_identity_notification_outbox(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.guard_identity_notification_outbox() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
begin
  if tg_op='DELETE' then raise exception 'notification intents retain their immutable evidence'; end if;
  if tg_op='INSERT' then
    if new.id<>new.challenge_id or new.state<>'pending' or not exists (
      select 1 from identity_lifecycle_challenges c where c.id=new.challenge_id
        and c.consumed_at is null and c.expires_at=new.expires_at
    ) then raise exception 'notification intent must match its live challenge'; end if;
  elsif old.id is distinct from new.id or old.challenge_id is distinct from new.challenge_id
    or old.encrypted_payload is distinct from new.encrypted_payload
    or old.created_at is distinct from new.created_at or old.expires_at is distinct from new.expires_at
    or old.state<>'pending' or new.state not in ('pending','cancelled','expired')
    or (old.delivered_at is not null and new.delivered_at is distinct from old.delivered_at)
    or new.attempts < old.attempts then
    raise exception 'notification intents may only leave pending once';
  end if;
  return new;
end;
$$;


--
-- Name: guard_identity_registration_policy(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.guard_identity_registration_policy() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
begin
  if tg_op='DELETE' then raise exception 'identity policy cannot be deleted'; end if;
  if old.singleton is distinct from new.singleton or new.revision <> old.revision+1 then
    raise exception 'identity policy requires an advancing revision';
  end if;
  return new;
end;
$$;


--
-- Name: guard_identity_user_generation(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.guard_identity_user_generation() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
declare security_changed boolean;
begin
  security_changed := old.password_hash is distinct from new.password_hash
    or old.email is distinct from new.email
    or old.status is distinct from new.status;
  if old.id is distinct from new.id or old.tenant_id is distinct from new.tenant_id
    or old.created_at is distinct from new.created_at
    or new.revision <> old.revision+1
    or (security_changed and new.authority_generation <> old.authority_generation+1)
    or (not security_changed and new.authority_generation not in (old.authority_generation,old.authority_generation+1))
    or (old.email is distinct from new.email and new.email_verified_at is not null) then
    raise exception 'identity user revisions and credential authority must advance consistently';
  end if;
  new.limits_revision := old.limits_revision + case when
    old.max_concurrency is distinct from new.max_concurrency
    or old.requests_per_minute is distinct from new.requests_per_minute then 1 else 0 end;
  return new;
end;
$$;


--
-- Name: guard_payment_credit(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.guard_payment_credit() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
begin
 if new.entry_kind='payment_credit' and not exists(select 1 from payment_orders where id=new.source_id and tenant_id=new.tenant_id and credit_usd=new.amount_usd and status='paid') then raise exception 'invalid payment credit'; end if;
 return new;
end $$;


--
-- Name: guard_registration_gift(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.guard_registration_gift() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
begin
 if new.entry_kind='registration_gift' then
  if new.idempotency_key <> 'registration-gift' or not exists(
   select 1 from identity_users u cross join identity_registration_policy p
   where u.id=new.source_id and u.tenant_id=new.tenant_id and p.singleton
     and p.gift_usd=new.amount_usd and u.created_at >= transaction_timestamp()
  ) then raise exception 'registration gift must match the new customer and policy'; end if;
 end if;
 return new;
end $$;


--
-- Name: guard_request_admission_ownership(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.guard_request_admission_ownership() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
begin
  if old.owns_client_admission is distinct from new.owns_client_admission then
    raise exception 'logical request admission ownership is immutable';
  end if;
  return new;
end
$$;


--
-- Name: guard_retail_billing_dispatch_evidence(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.guard_retail_billing_dispatch_evidence() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
declare
  previous_outcome text;
  previous_sequence integer;
begin
  perform 1 from billing_reservations
   where operation_id = new.operation_id and tenant_id = new.tenant_id for update;
  select evidence_sequence, outcome into previous_sequence, previous_outcome
    from billing_dispatch_evidence
   where operation_id = new.operation_id and attempt_number = new.attempt_number
   order by evidence_sequence desc limit 1;
  if new.evidence_sequence <> coalesce(previous_sequence, 0) + 1 then
    raise exception 'retail dispatch evidence must be consecutive';
  end if;
  if new.evidence_sequence > 2 or previous_outcome = new.outcome then
    raise exception 'retail dispatch evidence must add one bounded certainty transition';
  end if;
  if previous_outcome in ('sent', 'not_sent') and new.outcome <> previous_outcome then
    raise exception 'definitive retail dispatch evidence cannot be contradicted';
  end if;
  if new.outcome = 'sent' and exists (
    select 1 from billing_dispatch_evidence
     where operation_id = new.operation_id and attempt_number <> new.attempt_number and outcome = 'sent'
  ) then
    raise exception 'a retail operation can have only one executed attempt';
  end if;
  return new;
end;
$$;


--
-- Name: guard_retail_billing_dispatch_intent(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.guard_retail_billing_dispatch_intent() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
declare
  reservation billing_reservations%rowtype;
  last_attempt integer;
begin
  select * into reservation from billing_reservations
   where operation_id = new.operation_id and tenant_id = new.tenant_id for update;
  if not found or reservation.state <> 'held' or reservation.expires_at <= clock_timestamp() then
    raise exception 'dispatch requires a live held retail operation';
  end if;
  select coalesce(max(attempt_number), 0) into last_attempt
    from billing_dispatch_intents where operation_id = new.operation_id;
  if new.attempt_number <> last_attempt + 1 then
    raise exception 'retail dispatch attempts must be fresh and consecutive';
  end if;
  if exists (
    select 1 from billing_dispatch_intents intent
     where intent.operation_id = new.operation_id
       and coalesce((select evidence.outcome from billing_dispatch_evidence evidence
                      where evidence.operation_id = intent.operation_id
                        and evidence.attempt_number = intent.attempt_number
                      order by evidence.evidence_sequence desc limit 1), 'ambiguous') <> 'not_sent'
  ) then
    raise exception 'another retail attempt may already have executed';
  end if;
  return new;
end;
$$;


--
-- Name: guard_retail_billing_reservation_contract(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.guard_retail_billing_reservation_contract() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
begin
  if tg_op = 'INSERT' then
    new.expires_at := new.created_at + interval '30 minutes';
    if new.row_version <> 1 then
      raise exception 'retail billing operations begin at version one';
    end if;
    if not exists (
      select 1 from account_groups group_policy
       where group_policy.id = new.account_group_id and group_policy.enabled
         and group_policy.retail_multiplier_bps = new.effective_multiplier_bps
    ) or not exists (
      select 1 from retail_price_catalog catalog
       where catalog.singleton and catalog.generation = new.catalog_generation
         and catalog.published_revision_id = new.price_revision_id
    ) then
      raise exception 'new retail funds operations require current catalog and group policy';
    end if;
  elsif new.row_version <> old.row_version + 1 then
    raise exception 'retail billing operation version must advance exactly once';
  elsif old.request_fingerprint is distinct from new.request_fingerprint
    or old.reserved_usd is distinct from new.reserved_usd
    or old.key_generation is distinct from new.key_generation
    or old.user_generation is distinct from new.user_generation
    or old.tenant_generation is distinct from new.tenant_generation
    or old.route_revision is distinct from new.route_revision
    or old.catalog_generation is distinct from new.catalog_generation
    or old.expires_at is distinct from new.expires_at then
    raise exception 'retail billing admission facts are immutable';
  end if;
  return new;
end;
$$;


--
-- Name: guard_retail_billing_usage_component(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.guard_retail_billing_usage_component() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
declare
  unit_denominator numeric;
  usage_facts jsonb;
begin
  if new.quantity <> trunc(new.quantity) or new.quantity > 18446744073709551615 then
    raise exception 'retail usage quantities must be unsigned 64-bit integers';
  end if;
  if not exists (
    select 1 from billing_reservations reservation
    join retail_rates rate on rate.rate_card_id = reservation.rate_card_id
     where reservation.operation_id = new.operation_id and reservation.tenant_id = new.tenant_id
       and rate.id = new.rate_id and rate.dimension = new.dimension
       and rate.unit = new.unit and rate.rate_usd_per_unit = new.unit_rate_usd
  ) then
    raise exception 'usage component must match its frozen retail rate';
  end if;
  unit_denominator := case new.unit when 'per_1m_tokens' then 1000000 else 1 end;
  if new.exact_usd_numerator * unit_denominator
    <> new.quantity * new.unit_rate_usd * new.exact_usd_denominator then
    raise exception 'usage component fraction must match its quantity and rate';
  end if;
  select receipt.usage_facts into usage_facts from billing_usage_receipts receipt
   where receipt.operation_id = new.operation_id and receipt.tenant_id = new.tenant_id;
  if not found or not exists (
    select 1 from jsonb_array_elements(usage_facts -> 'quantities') usage
     where usage ->> 'dimension' = new.dimension
       and jsonb_typeof(usage -> 'quantity') = 'number'
       and (usage ->> 'quantity')::numeric = new.quantity
  ) then
    raise exception 'usage component must match its authoritative receipt quantity';
  end if;
  return new;
end;
$$;


--
-- Name: guard_retail_price_catalog(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.guard_retail_price_catalog() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
begin
  if tg_op = 'DELETE' then
    raise exception 'the retail price catalog cannot be deleted';
  end if;
  if new.singleton is distinct from old.singleton or new.generation <> old.generation + 1 then
    raise exception 'the retail catalog generation must advance exactly once';
  end if;
  new.updated_at := clock_timestamp();
  return new;
end;
$$;


--
-- Name: guard_retail_price_revision(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.guard_retail_price_revision() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
begin
  if tg_op = 'INSERT' then
    if new.status <> 'draft' or new.row_version <> 1 or new.checksum is not null
      or new.published_by is not null or new.published_at is not null or new.retired_at is not null then
      raise exception 'retail revisions must begin as clean drafts';
    end if;
    return new;
  end if;
  if new.row_version <> old.row_version + 1 then
    raise exception 'retail revision version must advance exactly once';
  end if;
  if old.checksum is not null and new.checksum is distinct from old.checksum then
    raise exception 'sealed retail document digest is immutable';
  end if;
  if old.status = 'draft' and new.status = 'draft' then
    if old.checksum is not null or new.checksum is null then
      raise exception 'a complete retail draft can be sealed only once';
    end if;
  elsif old.status = 'draft' and new.status = 'published' then
    if old.checksum is null or new.checksum is null then
      raise exception 'retail publication requires a sealed document';
    end if;
    new.effective_at := clock_timestamp();
    new.published_at := new.effective_at;
    new.updated_at := new.effective_at;
  end if;
  return new;
end;
$$;


--
-- Name: guard_subscription_charge(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.guard_subscription_charge() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
begin
 if not exists(select 1 from billing_reservations r join billing_usage_receipts u using(operation_id,tenant_id)
  where r.operation_id=new.operation_id and r.tenant_id=new.tenant_id and r.subscription_id=new.subscription_id
  and r.state='settled' and r.settled_usd=new.amount_usd and u.customer_charge_usd=new.amount_usd)
 then raise exception 'subscription charge requires matching settlement'; end if;
 return new;
end $$;


--
-- Name: guard_subscription_funding(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.guard_subscription_funding() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
declare s commerce_subscriptions;
begin
 if tg_op='UPDATE' then
  if old.subscription_id is distinct from new.subscription_id
   or old.subscription_generation is distinct from new.subscription_generation
   or old.subscription_periods is distinct from new.subscription_periods then raise exception 'funding source is immutable'; end if;
 elsif new.subscription_id is not null then
  perform 1 from identity_tenant_wallets where tenant_id=new.tenant_id for update;
  select * into s from commerce_subscriptions where id=new.subscription_id for update;
  if not found or s.tenant_id<>new.tenant_id or s.user_id<>new.user_id or s.revoked
    or s.starts_at>now() or s.ends_at<=now() or not commerce_subscription_available(s,new.held_usd) then
    raise exception 'subscription cannot fund request';
  end if;
  new.subscription_generation:=s.quota_generation;
  new.subscription_periods:=commerce_periods(s,now());
 end if;
 return new;
end $$;


--
-- Name: identity_guard_grant_request(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.identity_guard_grant_request() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
begin
  if tg_op='DELETE' then raise exception 'grant request is retained'; end if;
  if old.status<>'pending' or new.status='pending' or new.revision<>old.revision+1
    or row(new.id,new.requester_id,new.principal_id,new.tenant_id,new.role_id,new.role_revision,
      new.permissions,new.reason,new.expires_at,new.grant_expires_at,new.created_at)
      is distinct from row(old.id,old.requester_id,old.principal_id,old.tenant_id,old.role_id,
      old.role_revision,old.permissions,old.reason,old.expires_at,old.grant_expires_at,old.created_at)
  then raise exception 'invalid grant request transition'; end if;
  return new;
end;
$$;


--
-- Name: immutable_engagement_money(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.immutable_engagement_money() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
begin raise exception 'engagement money evidence is append only'; end $$;


--
-- Name: matches_announcement_groups(uuid, uuid, text[]); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.matches_announcement_groups(uid uuid, tenant uuid, groups text[]) RETURNS boolean
    LANGUAGE sql STABLE
    AS $$
    select cardinality(groups) = 0 or exists (
        select 1 from account_groups g
        left join model_key_group_grants mg on mg.account_group_id=g.id
            and mg.user_id=uid and mg.tenant_id=tenant
        where g.id=any(groups) and g.enabled and coalesce(mg.granted,g.visibility='public')
    )
$$;


--
-- Name: model_request_observation_valid(jsonb); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.model_request_observation_valid(document jsonb) RETURNS boolean
    LANGUAGE plpgsql IMMUTABLE PARALLEL SAFE
    AS $_$
declare
  spec record;
  item jsonb;
  number numeric;
begin
  if document is null or jsonb_typeof(document) <> 'object'
     or octet_length(document::text) > 1048576 then
    return false;
  end if;
  for spec in select * from (values
    ('{}'::text[], array['account','continuation','error','recovery','request','response','routing','scheduling','timings','transport']::text[]),
    ('{request}'::text[], array['clientApiKeyNameSnapshot','clientIp','compact','configRevision','endpoint','host','protocol','reasoningEffort','reasoningPreset','subagentKind','userAgent']::text[]),
    ('{account}'::text[], array['authenticationKind','email','name','planTypeSnapshot','notesSnapshot']::text[]),
    ('{routing}'::text[], array['groupNamesSnapshot','groupRefs','scope']::text[]),
    ('{error}'::text[], array['message','providerErrorCode','retryAfterMs']::text[]),
    ('{timings}'::text[], array['local','upstream']::text[]),
    ('{timings,local}'::text[], array['connectMs','firstEventMs','firstReasoningMs','firstTextMs','firstTokenMs','headersMs','latencyMs','transportDecisionWaitMs']::text[]),
    ('{timings,upstream}'::text[], array['processingMs','responseMs','apiOverheadMs','engineMs','engineIapiTtftMs','engineServiceTtftMs','engineIapiTbtMs','engineServiceTbtMs']::text[]),
    ('{scheduling}'::text[], array['accountSelectionWaitMs','admissionDecisionMs','capacityTotalSlots','capacityUsedSlots']::text[]),
    ('{transport}'::text[], array['connection','httpVersion','websocketPool']::text[]),
    ('{transport,connection}'::text[], array['ageMs','exitReason','id','idleMs']::text[]),
    ('{response}'::text[], array['responseModel']::text[]),
    ('{continuation}'::text[], array['previousResponseIdHash','unavailableReason']::text[]),
    ('{recovery}'::text[], array['retryDelayMs','totalLatencyMs']::text[])) as groups(path, allowed_keys) loop
    item := document #> spec.path;
    if item is not null and (jsonb_typeof(item) <> 'object' or item - spec.allowed_keys <> '{}'::jsonb) then
      return false;
    end if;
  end loop;
  for spec in select * from (values
    ('{request,configRevision}'::text[], 'number'),
    ('{request,protocol}'::text[], 'string'),
    ('{request,endpoint}'::text[], 'string'),
    ('{request,host}'::text[], 'string'),
    ('{request,clientApiKeyNameSnapshot}'::text[], 'string'),
    ('{account,planTypeSnapshot}'::text[], 'string'),
    ('{account,notesSnapshot}'::text[], 'string'),
    ('{account,name}'::text[], 'string'),
    ('{account,email}'::text[], 'string'),
    ('{account,authenticationKind}'::text[], 'string'),
    ('{routing,scope}'::text[], 'string'),
    ('{routing,groupRefs}'::text[], 'array'),
    ('{routing,groupNamesSnapshot}'::text[], 'array'),
    ('{error,providerErrorCode}'::text[], 'string'),
    ('{error,message}'::text[], 'string'),
    ('{error,retryAfterMs}'::text[], 'number'),
    ('{request,clientIp}'::text[], 'string'),
    ('{request,userAgent}'::text[], 'string'),
    ('{request,reasoningEffort}'::text[], 'string'),
    ('{request,reasoningPreset}'::text[], 'string'),
    ('{request,subagentKind}'::text[], 'string'),
    ('{request,compact}'::text[], 'boolean'),
    ('{timings,local,transportDecisionWaitMs}'::text[], 'number'),
    ('{timings,local,connectMs}'::text[], 'number'),
    ('{timings,local,headersMs}'::text[], 'number'),
    ('{timings,local,firstEventMs}'::text[], 'number'),
    ('{timings,local,firstReasoningMs}'::text[], 'number'),
    ('{timings,local,firstTextMs}'::text[], 'number'),
    ('{timings,local,firstTokenMs}'::text[], 'number'),
    ('{timings,local,latencyMs}'::text[], 'number'),
    ('{timings,upstream,processingMs}'::text[], 'number'),
    ('{timings,upstream,apiOverheadMs}'::text[], 'milliseconds'),
    ('{timings,upstream,engineMs}'::text[], 'milliseconds'),
    ('{timings,upstream,engineIapiTtftMs}'::text[], 'milliseconds'),
    ('{timings,upstream,engineServiceTtftMs}'::text[], 'milliseconds'),
    ('{timings,upstream,engineIapiTbtMs}'::text[], 'milliseconds'),
    ('{timings,upstream,engineServiceTbtMs}'::text[], 'milliseconds'),
    ('{scheduling,admissionDecisionMs}'::text[], 'number'),
    ('{scheduling,accountSelectionWaitMs}'::text[], 'number'),
    ('{scheduling,capacityUsedSlots}'::text[], 'number'),
    ('{scheduling,capacityTotalSlots}'::text[], 'number'),
    ('{transport,httpVersion}'::text[], 'string'),
    ('{transport,websocketPool}'::text[], 'string'),
    ('{transport,connection,id}'::text[], 'string'),
    ('{transport,connection,exitReason}'::text[], 'string'),
    ('{transport,connection,ageMs}'::text[], 'number'),
    ('{transport,connection,idleMs}'::text[], 'number'),
    ('{response,responseModel}'::text[], 'string'),
    ('{continuation,previousResponseIdHash}'::text[], 'string'),
    ('{continuation,unavailableReason}'::text[], 'string'),
    ('{recovery,retryDelayMs}'::text[], 'number'),
    ('{recovery,totalLatencyMs}'::text[], 'number'),
    ('{timings,upstream,responseMs}'::text[], 'number')) as fields(path, kind) loop
    item := document #> spec.path;
    if item is null or item = 'null'::jsonb then continue; end if;
    if spec.kind = 'milliseconds' then
      if jsonb_typeof(item) <> 'number' then return false; end if;
      number := (item #>> '{}')::numeric;
      if number < 0 or number > 9223372036854775807 then return false; end if;
      continue;
    end if;
    if jsonb_typeof(item) <> spec.kind then return false; end if;
    if spec.kind = 'number' then
      number := (item #>> '{}')::numeric;
      if item #>> '{}' !~ '^[0-9]+$' or number > 9223372036854775807 then return false; end if;
    elsif spec.kind = 'array' then
      if exists (select 1 from jsonb_array_elements(item) member where jsonb_typeof(member) <> 'string') then return false; end if;
    end if;
  end loop;
  if (document #> '{request,configRevision}' is not null
          and document #> '{request,configRevision}' <> 'null'::jsonb
          and document #> '{request,compact}' in ('true'::jsonb, 'false'::jsonb)
          and coalesce(length(document #>> '{request,protocol}'), 0) > 0
          and coalesce(length(document #>> '{request,endpoint}'), 0) > 0
          and jsonb_typeof(document #> '{routing,scope}') = 'string'
          and jsonb_typeof(document #> '{routing,groupRefs}') = 'array'
          and jsonb_typeof(document #> '{routing,groupNamesSnapshot}') = 'array') is not true then
    return false;
  end if;
  if document #>> '{request,clientIp}' is not null then
    perform (document #>> '{request,clientIp}')::inet;
  end if;
  return true;
exception when invalid_text_representation or numeric_value_out_of_range then
  return false;
end;
$_$;


--
-- Name: observe_ops_analytics_change(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.observe_ops_analytics_change() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
begin
    if TG_OP <> 'INSERT' then
        perform enqueue_request_analytics(OLD.model_request_id);
    end if;
    if TG_OP <> 'DELETE' then
        perform enqueue_request_analytics(NEW.model_request_id);
        return NEW;
    end if;
    return OLD;
end
$$;


--
-- Name: observe_request_analytics_change(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.observe_request_analytics_change() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
begin
    if TG_OP = 'DELETE' then
        perform enqueue_request_analytics(OLD.id);
        return OLD;
    end if;
    perform enqueue_request_analytics(NEW.id);
    return NEW;
end
$$;


--
-- Name: payment_order_effective_status(text, timestamp with time zone); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.payment_order_effective_status(status text, expires_at timestamp with time zone) RETURNS text
    LANGUAGE sql STABLE STRICT PARALLEL SAFE
    AS $$
  select case
    when status = 'pending' and expires_at <= current_timestamp then 'expired'
    else status
  end
$$;


--
-- Name: project_group_usage(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.project_group_usage() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
declare r record; old_document jsonb := '{}'; old_amount numeric := 0; old_time timestamptz;
begin
  if tg_op='UPDATE' then
    if old.outcome='succeeded' and old.downstream_committed_at is not null and old.cost_currency='USD'
      and (old.provider_kind is distinct from 'openai' or old.request_kind is distinct from 'prewarm')
      and ((old.client_transport='websocket' and old.client_status_code is null) or old.client_status_code between 200 and 399) then
      old_document:=old.request_observation_json; old_amount:=coalesce(old.cost_amount,0); old_time:=old.started_at;
    end if;
  end if;
  for r in select distinct value as id from jsonb_array_elements_text(coalesce(old_document#>'{routing,groupRefs}','[]')) loop
    insert into account_group_usage_totals values(r.id,date_trunc('minute',old_time),-old_amount)
    on conflict(group_id,minute) do update set amount_usd=account_group_usage_totals.amount_usd+excluded.amount_usd;
  end loop;
  if new.outcome='succeeded' and new.downstream_committed_at is not null and new.cost_currency='USD'
    and (new.provider_kind is distinct from 'openai' or new.request_kind is distinct from 'prewarm')
    and ((new.client_transport='websocket' and new.client_status_code is null) or new.client_status_code between 200 and 399) then
    for r in select distinct value as id from jsonb_array_elements_text(coalesce(new.request_observation_json#>'{routing,groupRefs}','[]')) loop
      insert into account_group_usage_totals values(r.id,date_trunc('minute',new.started_at),coalesce(new.cost_amount,0))
      on conflict(group_id,minute) do update set amount_usd=account_group_usage_totals.amount_usd+excluded.amount_usd;
    end loop;
  end if;
  return new;
end; $$;


--
-- Name: project_wallet_held_balance(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.project_wallet_held_balance() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
declare
  held_delta numeric(20,10);
begin
  if new.subscription_id is not null then return new; end if;
  if tg_op = 'INSERT' then
    held_delta := new.held_usd;
  else
    held_delta := new.held_usd - old.held_usd;
  end if;
  if held_delta <> 0 then
    update identity_tenant_wallets
       set held_usd = held_usd + held_delta,
           revision = revision + 1,
           updated_at = clock_timestamp()
     where tenant_id = new.wallet_tenant_id;
    if not found then
      raise exception 'tenant wallet is unavailable';
    end if;
  end if;
  return new;
end
$$;


--
-- Name: reject_customer_billing_evidence_mutation(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.reject_customer_billing_evidence_mutation() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
begin
  raise exception 'customer billing evidence is append-only';
end
$$;


--
-- Name: reject_identity_audit_mutation(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.reject_identity_audit_mutation() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
begin
  raise exception 'identity audit events are append-only';
end;
$$;


--
-- Name: reject_identity_consent_mutation(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.reject_identity_consent_mutation() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
begin raise exception 'agreement versions and consent evidence are append only'; end $$;


--
-- Name: reject_model_key_evidence_changes(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.reject_model_key_evidence_changes() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
begin
  raise exception 'model-key authority evidence is append-only';
end
$$;


--
-- Name: require_open_billing_dispatch(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.require_open_billing_dispatch() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
declare
  reservation_state text;
begin
  select state into reservation_state
    from billing_reservations
   where operation_id = new.operation_id and tenant_id = new.tenant_id
   for update;
  if reservation_state is distinct from 'held' then
    raise exception 'dispatch intent requires an open held billing reservation';
  end if;
  return new;
end
$$;


--
-- Name: settle_confirmed_referral(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.settle_confirmed_referral() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
declare paid numeric;
begin
 select paid_cny into paid from wallet_credit_commands where id=new.command_id;
 if paid is not null then insert into confirmed_recharges(id,tenant_id,amount_usd,paid_cny) values(new.command_id,new.tenant_id,new.amount_usd,paid); end if;
 return new;
end $$;


--
-- Name: settle_recharge_referral(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.settle_recharge_referral() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
declare settings jsonb; invitation referral_invitations%rowtype; rate numeric; cap numeric; earned numeric; amount numeric; override_row jsonb;
begin
 if not exists(select 1 from wallet_credit_commands where id=new.id and tenant_id=new.tenant_id)
 and not exists(select 1 from payment_orders where id=new.id and tenant_id=new.tenant_id and status='paid' and credit_usd=new.amount_usd and amount_cny=new.paid_cny) then raise exception 'invalid recharge evidence'; end if;
 select i.* into invitation from referral_invitations i join identity_users u on u.id=i.invitee_id where u.tenant_id=new.tenant_id;
 if not found then return new; end if;
 perform 1 from referral_accounts where user_id=invitation.inviter_id for update;
 select values->'referral' into settings from workspace_settings where kind='features';
 if not coalesce((settings->>'enabled')::boolean,false) then return new; end if;
 if (settings->>'eligibilityDays')::int>0 and clock_timestamp()>=invitation.created_at+make_interval(days=>(settings->>'eligibilityDays')::int) then return new; end if;
 select item into override_row from jsonb_array_elements(settings->'overrides') item where item->>'userId'=invitation.inviter_id::text;
 rate:=coalesce(nullif(override_row->>'rate',''),settings->>'rate')::numeric; cap:=(settings->>'cap')::numeric;
 select coalesce(sum(amount_usd),0) into earned from referral_rebates where inviter_id=invitation.inviter_id and invitee_id=invitation.invitee_id;
 amount:=trunc(new.amount_usd*rate/100,10);
 if cap>0 then amount:=least(amount,greatest(cap-earned,0)); end if;
 if amount>0 then insert into referral_rebates(recharge_id,inviter_id,invitee_id,amount_usd,rate,available_at) values(new.id,invitation.inviter_id,invitation.invitee_id,amount,rate,clock_timestamp()+make_interval(hours=>(settings->>'freezeHours')::int)); end if;
 return new;
end $$;


--
-- Name: sync_request_analytics_1d_counts(); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.sync_request_analytics_1d_counts() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
declare
    old_day timestamptz;
    new_day timestamptz;
    delta bigint;
begin
    if TG_OP <> 'INSERT' then
        old_day := date_bin(interval '1 day',OLD.bucket_start,timestamptz '2000-01-01 UTC');
    end if;
    if TG_OP <> 'DELETE' then
        new_day := date_bin(interval '1 day',NEW.bucket_start,timestamptz '2000-01-01 UTC');
    end if;
    if TG_OP = 'UPDATE' and
        (old_day,OLD.collection,OLD.dimensions[1],OLD.outcome,OLD.schema_version,OLD.histogram_version)
        is not distinct from
        (new_day,NEW.collection,NEW.dimensions[1],NEW.outcome,NEW.schema_version,NEW.histogram_version) then
        if NEW.collection in ('account','key') then
            delta := NEW.request_count - OLD.request_count;
            if delta <> 0 then
                update request_analytics_1d_counts set request_count=request_count+delta
                where collection=NEW.collection and bucket_start=new_day and dimension=NEW.dimensions[1]
                    and outcome=NEW.outcome and schema_version=NEW.schema_version and histogram_version=NEW.histogram_version;
            end if;
        end if;
        return null;
    end if;
    if TG_OP <> 'INSERT' and OLD.collection in ('account','key') then
        update request_analytics_1d_counts set request_count=request_count-OLD.request_count
        where collection=OLD.collection and bucket_start=old_day and dimension=OLD.dimensions[1]
            and outcome=OLD.outcome and schema_version=OLD.schema_version and histogram_version=OLD.histogram_version;
        delete from request_analytics_1d_counts
        where collection=OLD.collection and bucket_start=old_day and dimension=OLD.dimensions[1]
            and outcome=OLD.outcome and schema_version=OLD.schema_version and histogram_version=OLD.histogram_version
            and request_count=0;
    end if;
    if TG_OP <> 'DELETE' and NEW.collection in ('account','key') then
        insert into request_analytics_1d_counts values(new_day,NEW.collection,NEW.dimensions[1],NEW.outcome,NEW.schema_version,NEW.histogram_version,NEW.request_count)
        on conflict(collection,bucket_start,dimension,outcome,schema_version,histogram_version)
        do update set request_count=request_analytics_1d_counts.request_count+excluded.request_count;
    end if;
    return null;
end;
$$;


--
-- Name: account_group_accounts; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.account_group_accounts (
    account_group_id text NOT NULL,
    provider_account_id text NOT NULL,
    created_at timestamp with time zone NOT NULL
);


--
-- Name: account_group_usage_totals; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.account_group_usage_totals (
    group_id text NOT NULL,
    minute timestamp with time zone NOT NULL,
    amount_usd numeric(30,10) NOT NULL
);


--
-- Name: account_groups; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.account_groups (
    id text NOT NULL,
    name text NOT NULL,
    description text,
    enabled boolean DEFAULT true NOT NULL,
    created_at timestamp with time zone NOT NULL,
    updated_at timestamp with time zone NOT NULL,
    color text NOT NULL,
    fast_mode text DEFAULT 'default'::text NOT NULL,
    allow_image_generation boolean DEFAULT true NOT NULL,
    visibility text DEFAULT 'private'::text NOT NULL,
    retail_multiplier_bps integer DEFAULT 10000 NOT NULL,
    model_routes_json jsonb,
    pricing_json jsonb DEFAULT '{"peak": null, "modelPrices": {}}'::jsonb NOT NULL,
    platform text,
    controls_json jsonb DEFAULT '{"userOverrides": {}, "requestsPerMinute": 0}'::jsonb NOT NULL,
    CONSTRAINT account_groups_color_ck CHECK ((color ~ '^#[0-9A-F]{8}$'::text)),
    CONSTRAINT account_groups_controls_object CHECK ((jsonb_typeof(controls_json) = 'object'::text)),
    CONSTRAINT account_groups_description_ck CHECK (((description IS NULL) OR ((octet_length(description) <= 4096) AND (description !~ '[[:cntrl:]]'::text)))),
    CONSTRAINT account_groups_fast_mode_check CHECK ((fast_mode = ANY (ARRAY['default'::text, 'enabled'::text, 'disabled'::text]))),
    CONSTRAINT account_groups_id_ck CHECK ((id ~ '^grp_[0-9a-f]{32}$'::text)),
    CONSTRAINT account_groups_model_routes_json_check CHECK (((model_routes_json IS NULL) OR (jsonb_typeof(model_routes_json) = 'object'::text))),
    CONSTRAINT account_groups_name_ck CHECK (((char_length(btrim(name)) >= 1) AND (char_length(btrim(name)) <= 100) AND (name = btrim(name)) AND (name !~ '[[:cntrl:]]'::text))),
    CONSTRAINT account_groups_platform_check CHECK ((platform = ANY (ARRAY['openai'::text, 'openai_api'::text, 'xai'::text, 'claude'::text, 'gemini'::text]))),
    CONSTRAINT account_groups_retail_multiplier_bps_check CHECK (((retail_multiplier_bps >= 0) AND (retail_multiplier_bps <= 1000000))),
    CONSTRAINT account_groups_time_ck CHECK ((created_at <= updated_at)),
    CONSTRAINT account_groups_visibility_check CHECK ((visibility = ANY (ARRAY['private'::text, 'public'::text])))
);


--
-- Name: admin_audit_events; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.admin_audit_events (
    id text NOT NULL,
    actor_kind text NOT NULL,
    actor_admin_user_id text,
    actor_ref text NOT NULL,
    admin_request_id text,
    action text NOT NULL,
    entity_kind text NOT NULL,
    entity_ref text NOT NULL,
    config_revision bigint,
    changed_fields text[] DEFAULT '{}'::text[] NOT NULL,
    created_at timestamp with time zone NOT NULL,
    CONSTRAINT admin_audit_events_actor_identity_ck CHECK (((actor_admin_user_id IS NULL) OR ((actor_kind = 'admin_session'::text) AND (actor_ref = ('admin:'::text || actor_admin_user_id))))),
    CONSTRAINT admin_audit_events_actor_kind_ck CHECK ((actor_kind = ANY (ARRAY['admin_session'::text, 'admin_api_key'::text, 'system'::text, 'anonymous'::text, 'management_session'::text]))),
    CONSTRAINT admin_audit_events_changed_fields_ck CHECK (((cardinality(changed_fields) <= 64) AND (array_position(changed_fields, NULL::text) IS NULL))),
    CONSTRAINT admin_audit_events_config_revision_ck CHECK (((config_revision IS NULL) OR (config_revision > 0))),
    CONSTRAINT admin_audit_events_management_actor_ck CHECK (((actor_kind <> 'management_session'::text) OR ((actor_admin_user_id IS NULL) AND (actor_ref ~ '^management:[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$'::text))))
);


--
-- Name: admin_users; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.admin_users (
    id text NOT NULL,
    password_hash text NOT NULL,
    created_at timestamp with time zone NOT NULL,
    updated_at timestamp with time zone NOT NULL,
    CONSTRAINT admin_users_time_ck CHECK ((created_at <= updated_at))
);


--
-- Name: announcement_reads; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.announcement_reads (
    announcement_id uuid NOT NULL,
    user_id uuid NOT NULL,
    revision bigint NOT NULL,
    read_at timestamp with time zone DEFAULT clock_timestamp() NOT NULL
);


--
-- Name: announcements; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.announcements (
    id uuid NOT NULL,
    title text NOT NULL,
    content text NOT NULL,
    status text NOT NULL,
    delivery text NOT NULL,
    group_ids text[] DEFAULT '{}'::text[] NOT NULL,
    starts_at timestamp with time zone,
    ends_at timestamp with time zone,
    created_at timestamp with time zone DEFAULT clock_timestamp() NOT NULL,
    updated_at timestamp with time zone DEFAULT clock_timestamp() NOT NULL,
    revision bigint DEFAULT 1 NOT NULL,
    created_by uuid NOT NULL,
    sync_mail boolean DEFAULT false NOT NULL,
    CONSTRAINT announcements_check CHECK (((ends_at IS NULL) OR (starts_at IS NULL) OR (ends_at > starts_at))),
    CONSTRAINT announcements_content_check CHECK (((length(content) >= 1) AND (length(content) <= 100000))),
    CONSTRAINT announcements_delivery_check CHECK ((delivery = ANY (ARRAY['silent'::text, 'popup'::text]))),
    CONSTRAINT announcements_status_check CHECK ((status = ANY (ARRAY['draft'::text, 'published'::text, 'archived'::text]))),
    CONSTRAINT announcements_title_check CHECK (((length(title) >= 1) AND (length(title) <= 160)))
);


--
-- Name: application_settings; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.application_settings (
    kind text NOT NULL,
    revision bigint DEFAULT 1 NOT NULL,
    "values" jsonb DEFAULT '{}'::jsonb NOT NULL,
    credentials jsonb,
    updated_at timestamp with time zone DEFAULT clock_timestamp() NOT NULL,
    CONSTRAINT application_settings_kind_check CHECK ((kind = ANY (ARRAY['mail'::text, 'payment'::text, 'audit'::text]))),
    CONSTRAINT application_settings_revision_check CHECK ((revision > 0))
);


--
-- Name: authentication_failures; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.authentication_failures (
    source_digest bytea NOT NULL,
    failures integer DEFAULT 0 NOT NULL,
    window_start timestamp with time zone DEFAULT clock_timestamp() NOT NULL,
    blocked_until timestamp with time zone
);


--
-- Name: authentication_security; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.authentication_security (
    singleton boolean DEFAULT true NOT NULL,
    revision bigint DEFAULT 1 NOT NULL,
    policy jsonb DEFAULT '{}'::jsonb NOT NULL,
    encrypted bytea DEFAULT '\x'::bytea NOT NULL,
    idle_timeout_enabled_at timestamp with time zone,
    CONSTRAINT authentication_security_revision_check CHECK ((revision > 0)),
    CONSTRAINT authentication_security_singleton_check CHECK (singleton)
);


--
-- Name: backup_records; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.backup_records (
    id text NOT NULL,
    trigger_kind text NOT NULL,
    status text NOT NULL,
    scheduled_at timestamp with time zone,
    object_key text NOT NULL,
    size_bytes bigint,
    sha256 text,
    expires_at timestamp with time zone,
    attempt_count integer DEFAULT 0 NOT NULL,
    error_code text,
    error_message text,
    started_at timestamp with time zone,
    completed_at timestamp with time zone,
    created_at timestamp with time zone NOT NULL,
    updated_at timestamp with time zone NOT NULL,
    CONSTRAINT backup_records_artifact_ck CHECK ((((status <> ALL (ARRAY['uploading'::text, 'completed'::text])) OR ((size_bytes IS NOT NULL) AND (sha256 IS NOT NULL))) AND ((size_bytes IS NULL) OR (size_bytes >= 0)) AND ((sha256 IS NULL) OR (sha256 ~ '^[0-9a-f]{64}$'::text)))),
    CONSTRAINT backup_records_attempt_ck CHECK ((attempt_count >= 0)),
    CONSTRAINT backup_records_completion_order_ck CHECK (((completed_at IS NULL) OR (completed_at >= started_at))),
    CONSTRAINT backup_records_error_ck CHECK ((((error_code IS NULL) = (error_message IS NULL)) AND ((status <> 'failed'::text) OR ((error_code IS NOT NULL) AND (error_message IS NOT NULL))) AND ((status <> ALL (ARRAY['queued'::text, 'dumping'::text, 'uploading'::text, 'completed'::text])) OR (error_code IS NULL)))),
    CONSTRAINT backup_records_expiry_ck CHECK (((expires_at IS NULL) OR (expires_at >= created_at))),
    CONSTRAINT backup_records_id_ck CHECK ((id ~ '^backup_[0-9a-f]{32}$'::text)),
    CONSTRAINT backup_records_lifecycle_ck CHECK (((created_at <= updated_at) AND ((started_at IS NULL) OR (started_at >= created_at)) AND ((completed_at IS NULL) OR (completed_at >= created_at)) AND (((status = 'queued'::text) AND (started_at IS NULL) AND (completed_at IS NULL)) OR ((status = ANY (ARRAY['dumping'::text, 'uploading'::text])) AND (started_at IS NOT NULL) AND (completed_at IS NULL)) OR ((status = ANY (ARRAY['completed'::text, 'failed'::text, 'deleting'::text])) AND (started_at IS NOT NULL) AND (completed_at IS NOT NULL))))),
    CONSTRAINT backup_records_status_ck CHECK ((status = ANY (ARRAY['queued'::text, 'dumping'::text, 'uploading'::text, 'completed'::text, 'failed'::text, 'deleting'::text]))),
    CONSTRAINT backup_records_trigger_kind_ck CHECK (((trigger_kind = ANY (ARRAY['manual'::text, 'scheduled'::text])) AND (((trigger_kind = 'manual'::text) AND (scheduled_at IS NULL)) OR ((trigger_kind = 'scheduled'::text) AND (scheduled_at IS NOT NULL)))))
);


--
-- Name: backup_settings; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.backup_settings (
    id bigint NOT NULL,
    storage_revision bigint DEFAULT 1 NOT NULL,
    endpoint text,
    region text,
    bucket text,
    access_key_id text,
    secret_access_key text,
    prefix text,
    force_path_style boolean DEFAULT false NOT NULL,
    schedule_enabled boolean DEFAULT false NOT NULL,
    cron_expression text,
    schedule_timezone text DEFAULT 'Asia/Shanghai'::text,
    retention_days bigint DEFAULT 0 NOT NULL,
    retention_count bigint DEFAULT 0 NOT NULL,
    next_run_at timestamp with time zone,
    last_verified_at timestamp with time zone,
    updated_at timestamp with time zone NOT NULL,
    storage_enabled boolean DEFAULT true NOT NULL,
    CONSTRAINT backup_settings_cursor_ck CHECK ((((NOT schedule_enabled) AND (next_run_at IS NULL)) OR (schedule_enabled AND (next_run_at IS NOT NULL)))),
    CONSTRAINT backup_settings_endpoint_ck CHECK (((endpoint IS NULL) OR ((endpoint ~ '^https?://'::text) AND (endpoint !~ '[[:space:][:cntrl:]]'::text) AND (endpoint !~ '://[^/]*@'::text)))),
    CONSTRAINT backup_settings_lengths_ck CHECK ((((bucket IS NULL) OR ((octet_length(bucket) >= 1) AND (octet_length(bucket) <= 255) AND (bucket !~ '[[:cntrl:]]'::text))) AND ((region IS NULL) OR ((octet_length(region) >= 1) AND (octet_length(region) <= 64) AND (region !~ '[[:cntrl:]]'::text))) AND ((prefix IS NULL) OR ((octet_length(prefix) <= 1024) AND (prefix !~ '[[:cntrl:]]'::text))) AND ((access_key_id IS NULL) OR ((octet_length(access_key_id) >= 1) AND (octet_length(access_key_id) <= 255) AND (access_key_id !~ '[[:cntrl:]]'::text))) AND ((secret_access_key IS NULL) OR ((octet_length(secret_access_key) >= 1) AND (octet_length(secret_access_key) <= 512) AND (secret_access_key !~ '[[:cntrl:]]'::text))))),
    CONSTRAINT backup_settings_revision_ck CHECK ((storage_revision > 0)),
    CONSTRAINT backup_settings_schedule_ck CHECK ((((cron_expression IS NULL) OR (cron_expression ~ '^[^[:space:]]+([[:space:]]+[^[:space:]]+){4}$'::text)) AND ((schedule_timezone IS NULL) OR ((octet_length(schedule_timezone) >= 1) AND (octet_length(schedule_timezone) <= 64) AND (schedule_timezone !~ '[[:cntrl:]]'::text))) AND (retention_days >= 0) AND (retention_count >= 0) AND ((NOT schedule_enabled) OR ((endpoint IS NOT NULL) AND (bucket IS NOT NULL) AND (region IS NOT NULL) AND (access_key_id IS NOT NULL) AND (secret_access_key IS NOT NULL) AND (prefix IS NOT NULL) AND (cron_expression IS NOT NULL) AND (schedule_timezone IS NOT NULL) AND (last_verified_at IS NOT NULL))))),
    CONSTRAINT backup_settings_singleton_ck CHECK ((id = 1))
);


--
-- Name: billing_dispatch_evidence; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.billing_dispatch_evidence (
    operation_id text NOT NULL,
    tenant_id uuid NOT NULL,
    attempt_number integer NOT NULL,
    evidence_sequence integer NOT NULL,
    outcome text NOT NULL,
    evidence_reference text,
    recorded_by text NOT NULL,
    actor_id uuid,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT billing_dispatch_evidence_actor_ck CHECK ((recorded_by = ANY (ARRAY['provider'::text, 'gateway'::text, 'management_principal'::text, 'system'::text]))),
    CONSTRAINT billing_dispatch_evidence_outcome_ck CHECK ((outcome = ANY (ARRAY['not_sent'::text, 'sent'::text, 'ambiguous'::text]))),
    CONSTRAINT billing_dispatch_evidence_reference_ck CHECK (((evidence_reference IS NULL) OR (octet_length(evidence_reference) <= 512))),
    CONSTRAINT billing_dispatch_evidence_sequence_ck CHECK ((evidence_sequence > 0))
);


--
-- Name: billing_dispatch_intents; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.billing_dispatch_intents (
    operation_id text NOT NULL,
    tenant_id uuid NOT NULL,
    attempt_number integer NOT NULL,
    provider_kind text NOT NULL,
    upstream_model_id text NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    provider_account_id text NOT NULL,
    request_profile_generation bigint NOT NULL,
    egress_generation bigint NOT NULL,
    fingerprint bytea NOT NULL,
    CONSTRAINT billing_dispatch_intents_attempt_ck CHECK ((attempt_number > 0)),
    CONSTRAINT billing_dispatch_intents_bounded_attempt_ck CHECK ((attempt_number <= 100)),
    CONSTRAINT billing_dispatch_intents_metadata_ck CHECK (((octet_length(provider_account_id) >= 1) AND (octet_length(provider_account_id) <= 128) AND (request_profile_generation > 0) AND (egress_generation > 0) AND (octet_length(fingerprint) = 32))),
    CONSTRAINT billing_dispatch_intents_model_ck CHECK (((octet_length(upstream_model_id) >= 1) AND (octet_length(upstream_model_id) <= 256) AND (upstream_model_id = btrim(upstream_model_id)))),
    CONSTRAINT billing_dispatch_intents_provider_ck CHECK (((octet_length(provider_kind) >= 1) AND (octet_length(provider_kind) <= 64) AND (provider_kind = btrim(provider_kind))))
);


--
-- Name: billing_reconciliation_cases; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.billing_reconciliation_cases (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    operation_id text NOT NULL,
    tenant_id uuid NOT NULL,
    reason text NOT NULL,
    state text DEFAULT 'open'::text NOT NULL,
    held_usd numeric(20,10) NOT NULL,
    known_charge_usd numeric(20,10),
    unresolved_usd numeric(20,10),
    opened_at timestamp with time zone DEFAULT now() NOT NULL,
    resolved_at timestamp with time zone,
    resolved_by uuid,
    resolution text,
    resolved_actor_kind text,
    CONSTRAINT billing_reconciliation_cases_money_ck CHECK (((held_usd >= (0)::numeric) AND ((known_charge_usd IS NULL) OR (known_charge_usd >= (0)::numeric)) AND ((unresolved_usd IS NULL) OR (unresolved_usd >= (0)::numeric)))),
    CONSTRAINT billing_reconciliation_cases_reason_ck CHECK ((reason = ANY (ARRAY['dispatch_unknown'::text, 'usage_incomplete'::text, 'usage_unrecognized'::text, 'charge_exceeds_hold'::text, 'settlement_unavailable'::text]))),
    CONSTRAINT billing_reconciliation_cases_state_ck CHECK ((((state = 'open'::text) AND (resolved_at IS NULL) AND (resolved_by IS NULL) AND (resolved_actor_kind IS NULL) AND (resolution IS NULL)) OR ((state = 'resolved'::text) AND (resolved_at IS NOT NULL) AND (resolution IS NOT NULL) AND (resolved_actor_kind IS NOT NULL) AND ((octet_length(resolution) >= 1) AND (octet_length(resolution) <= 512)) AND (resolution = btrim(resolution)) AND (((resolved_actor_kind = 'system'::text) AND (resolved_by IS NULL)) OR ((resolved_actor_kind = 'management_principal'::text) AND (resolved_by IS NOT NULL))))))
);


--
-- Name: billing_reconciliation_events; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.billing_reconciliation_events (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    case_id uuid NOT NULL,
    event_kind text NOT NULL,
    actor_kind text NOT NULL,
    actor_id uuid,
    facts jsonb DEFAULT '{}'::jsonb NOT NULL,
    idempotency_key text NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT billing_reconciliation_events_actor_ck CHECK ((actor_kind = ANY (ARRAY['system'::text, 'management_principal'::text]))),
    CONSTRAINT billing_reconciliation_events_facts_ck CHECK ((jsonb_typeof(facts) = 'object'::text)),
    CONSTRAINT billing_reconciliation_events_kind_ck CHECK ((event_kind = ANY (ARRAY['opened'::text, 'evidence_added'::text, 'charge_captured'::text, 'funds_released'::text, 'waived'::text, 'resolved'::text])))
);


--
-- Name: billing_reservation_events; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.billing_reservation_events (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    operation_id text NOT NULL,
    tenant_id uuid NOT NULL,
    event_kind text NOT NULL,
    amount_usd numeric(20,10) NOT NULL,
    actor_kind text NOT NULL,
    actor_id uuid,
    idempotency_key text NOT NULL,
    facts jsonb DEFAULT '{}'::jsonb NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT billing_reservation_events_actor_ck CHECK ((actor_kind = ANY (ARRAY['system'::text, 'customer_user'::text, 'management_principal'::text]))),
    CONSTRAINT billing_reservation_events_amount_ck CHECK ((amount_usd >= (0)::numeric)),
    CONSTRAINT billing_reservation_events_json_ck CHECK ((jsonb_typeof(facts) = 'object'::text)),
    CONSTRAINT billing_reservation_events_kind_ck CHECK ((event_kind = ANY (ARRAY['reserved'::text, 'settled'::text, 'released'::text, 'reconciliation_opened'::text, 'reconciliation_resolved'::text, 'dispatch_intent'::text, 'dispatch_evidence'::text])))
);


--
-- Name: billing_reservations; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.billing_reservations (
    operation_id text NOT NULL,
    tenant_id uuid NOT NULL,
    user_id uuid NOT NULL,
    model_key_id text NOT NULL,
    account_group_id text NOT NULL,
    wallet_tenant_id uuid NOT NULL,
    requested_public_model_id text NOT NULL,
    service_tier text NOT NULL,
    price_revision_id uuid NOT NULL,
    rate_card_id uuid NOT NULL,
    quote_usd numeric(20,10) NOT NULL,
    latest_settled_charge_usd numeric(20,10) NOT NULL,
    initial_hold_usd numeric(20,10) NOT NULL,
    reserved_usd numeric(20,10) NOT NULL,
    held_usd numeric(20,10) NOT NULL,
    settled_usd numeric(20,10) DEFAULT 0 NOT NULL,
    released_usd numeric(20,10) DEFAULT 0 NOT NULL,
    effective_multiplier_bps integer NOT NULL,
    input_token_bound bigint NOT NULL,
    output_token_bound bigint NOT NULL,
    quote_bounds jsonb NOT NULL,
    frozen_price_snapshot jsonb NOT NULL,
    state text DEFAULT 'held'::text NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    settled_at timestamp with time zone,
    request_fingerprint bytea NOT NULL,
    key_generation bigint NOT NULL,
    user_generation bigint NOT NULL,
    tenant_generation bigint NOT NULL,
    route_revision bigint NOT NULL,
    catalog_generation bigint NOT NULL,
    expires_at timestamp with time zone NOT NULL,
    row_version bigint DEFAULT 1 NOT NULL,
    subscription_id uuid,
    subscription_generation bigint,
    subscription_periods jsonb,
    CONSTRAINT billing_reservations_expiry_ck CHECK ((expires_at > created_at)),
    CONSTRAINT billing_reservations_fingerprint_ck CHECK ((octet_length(request_fingerprint) = 32)),
    CONSTRAINT billing_reservations_generations_ck CHECK (((key_generation > 0) AND (user_generation > 0) AND (tenant_generation > 0) AND (route_revision > 0) AND (catalog_generation > 0))),
    CONSTRAINT billing_reservations_money_ck CHECK (((quote_usd >= (0)::numeric) AND (latest_settled_charge_usd >= (0)::numeric) AND (initial_hold_usd >= (0)::numeric) AND (reserved_usd >= (0)::numeric) AND (held_usd >= (0)::numeric) AND (settled_usd >= (0)::numeric) AND (released_usd >= (0)::numeric) AND (reserved_usd = ((held_usd + settled_usd) + released_usd)) AND (initial_hold_usd <= reserved_usd) AND (initial_hold_usd = GREATEST(quote_usd, (latest_settled_charge_usd * (2)::numeric))))),
    CONSTRAINT billing_reservations_operation_ck CHECK (((octet_length(operation_id) >= 1) AND (octet_length(operation_id) <= 128) AND (operation_id = btrim(operation_id)))),
    CONSTRAINT billing_reservations_policy_ck CHECK (((effective_multiplier_bps >= 0) AND (effective_multiplier_bps <= 1000000) AND (input_token_bound > 0) AND (output_token_bound > 0) AND (jsonb_typeof(quote_bounds) = 'object'::text) AND (jsonb_typeof(frozen_price_snapshot) = 'object'::text))),
    CONSTRAINT billing_reservations_public_model_ck CHECK (((octet_length(requested_public_model_id) >= 1) AND (octet_length(requested_public_model_id) <= 256) AND (requested_public_model_id = btrim(requested_public_model_id)))),
    CONSTRAINT billing_reservations_row_version_check CHECK ((row_version > 0)),
    CONSTRAINT billing_reservations_snapshot_size_ck CHECK (((octet_length((quote_bounds)::text) <= 32768) AND (octet_length((frozen_price_snapshot)::text) <= 32768))),
    CONSTRAINT billing_reservations_state_ck CHECK ((((state = ANY (ARRAY['held'::text, 'reconciliation_required'::text])) AND (settled_at IS NULL) AND (settled_usd = (0)::numeric) AND (released_usd = (0)::numeric)) OR ((state = 'settled'::text) AND (held_usd = (0)::numeric) AND (settled_at IS NOT NULL)) OR ((state = 'released'::text) AND (held_usd = (0)::numeric) AND (settled_usd = (0)::numeric) AND (settled_at IS NOT NULL)))),
    CONSTRAINT billing_reservations_tier_ck CHECK (((octet_length(service_tier) >= 1) AND (octet_length(service_tier) <= 64) AND (service_tier = btrim(service_tier)))),
    CONSTRAINT billing_reservations_time_ck CHECK ((created_at <= updated_at)),
    CONSTRAINT billing_reservations_wallet_tenant_ck CHECK ((wallet_tenant_id = tenant_id)),
    CONSTRAINT billing_subscription_facts_ck CHECK ((((subscription_id IS NULL) AND (subscription_generation IS NULL) AND (subscription_periods IS NULL)) OR ((subscription_id IS NOT NULL) AND (subscription_generation > 0) AND (jsonb_typeof(subscription_periods) = 'object'::text))))
);


--
-- Name: billing_usage_components; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.billing_usage_components (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    operation_id text NOT NULL,
    tenant_id uuid NOT NULL,
    rate_id uuid NOT NULL,
    dimension text NOT NULL,
    unit text NOT NULL,
    quantity numeric(30,10) NOT NULL,
    unit_rate_usd numeric(20,10) NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    exact_usd_numerator numeric(60,0) NOT NULL,
    exact_usd_denominator numeric(30,0) NOT NULL,
    CONSTRAINT billing_usage_components_amount_ck CHECK (((quantity >= (0)::numeric) AND (unit_rate_usd >= (0)::numeric))),
    CONSTRAINT billing_usage_components_dimension_ck CHECK (((octet_length(dimension) >= 1) AND (octet_length(dimension) <= 64) AND (dimension = btrim(dimension)))),
    CONSTRAINT billing_usage_components_exact_ck CHECK (((exact_usd_numerator >= (0)::numeric) AND (exact_usd_denominator > (0)::numeric))),
    CONSTRAINT billing_usage_components_unit_ck CHECK (((octet_length(unit) >= 1) AND (octet_length(unit) <= 32) AND (unit = btrim(unit))))
);


--
-- Name: billing_usage_evidence; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.billing_usage_evidence (
    operation_id text NOT NULL,
    tenant_id uuid NOT NULL,
    evidence_sequence integer NOT NULL,
    authority text NOT NULL,
    complete boolean NOT NULL,
    usage_facts jsonb NOT NULL,
    evidence_reference text,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT billing_usage_evidence_authority_ck CHECK ((authority = ANY (ARRAY['provider_reported'::text, 'provider_native'::text, 'operator_reconciled'::text]))),
    CONSTRAINT billing_usage_evidence_facts_ck CHECK ((jsonb_typeof(usage_facts) = 'object'::text)),
    CONSTRAINT billing_usage_evidence_reference_ck CHECK (((evidence_reference IS NULL) OR (octet_length(evidence_reference) <= 512))),
    CONSTRAINT billing_usage_evidence_sequence_ck CHECK ((evidence_sequence > 0))
);


--
-- Name: billing_usage_receipts; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.billing_usage_receipts (
    operation_id text NOT NULL,
    tenant_id uuid NOT NULL,
    usage_evidence_sequence integer NOT NULL,
    authority text NOT NULL,
    usage_facts jsonb NOT NULL,
    customer_charge_usd numeric(20,10) NOT NULL,
    price_revision_id uuid NOT NULL,
    frozen_price_snapshot jsonb NOT NULL,
    dispatch_certainty text NOT NULL,
    settled_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT billing_usage_receipts_authority_ck CHECK ((authority = ANY (ARRAY['provider_reported'::text, 'provider_native'::text, 'operator_reconciled'::text]))),
    CONSTRAINT billing_usage_receipts_charge_ck CHECK ((customer_charge_usd >= (0)::numeric)),
    CONSTRAINT billing_usage_receipts_dispatch_ck CHECK ((dispatch_certainty = ANY (ARRAY['sent'::text, 'not_sent'::text]))),
    CONSTRAINT billing_usage_receipts_json_ck CHECK (((jsonb_typeof(usage_facts) = 'object'::text) AND (jsonb_typeof(frozen_price_snapshot) = 'object'::text)))
);


--
-- Name: client_api_key_budget_windows; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.client_api_key_budget_windows (
    client_api_key_id text NOT NULL,
    daily_start timestamp with time zone NOT NULL,
    daily_end timestamp with time zone NOT NULL,
    weekly_start timestamp with time zone NOT NULL,
    weekly_end timestamp with time zone NOT NULL,
    daily_used_usd numeric(20,10) DEFAULT 0 NOT NULL,
    weekly_used_usd numeric(20,10) DEFAULT 0 NOT NULL,
    CONSTRAINT client_api_key_budget_windows_daily_used_usd_check CHECK ((daily_used_usd >= (0)::numeric)),
    CONSTRAINT client_api_key_budget_windows_weekly_used_usd_check CHECK ((weekly_used_usd >= (0)::numeric))
);


--
-- Name: client_api_key_charge_events; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.client_api_key_charge_events (
    request_id text NOT NULL,
    client_api_key_id text NOT NULL,
    completed_at timestamp with time zone NOT NULL,
    amount_usd numeric(20,10) NOT NULL,
    CONSTRAINT client_api_key_charge_events_amount_usd_check CHECK ((amount_usd >= (0)::numeric))
);


--
-- Name: client_api_keys; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.client_api_keys (
    id text NOT NULL,
    name text NOT NULL,
    label text,
    enabled boolean DEFAULT true NOT NULL,
    max_concurrency bigint DEFAULT 0 NOT NULL,
    requests_per_minute bigint DEFAULT 0 NOT NULL,
    last_used_at timestamp with time zone,
    created_at timestamp with time zone NOT NULL,
    updated_at timestamp with time zone NOT NULL,
    daily_limit_usd numeric(20,10) DEFAULT 0 NOT NULL,
    weekly_limit_usd numeric(20,10) DEFAULT 0 NOT NULL,
    provider_request_profiles_json jsonb DEFAULT '{}'::jsonb NOT NULL,
    key_digest bytea NOT NULL,
    key_prefix text NOT NULL,
    tenant_id uuid,
    user_id uuid,
    account_group_id text,
    wallet_tenant_id uuid,
    authority_generation bigint DEFAULT 1 NOT NULL,
    revision bigint DEFAULT 1 NOT NULL,
    expires_at timestamp with time zone,
    revoked_at timestamp with time zone,
    supersedes_key_id text,
    quarantined_at timestamp with time zone,
    former_enabled boolean,
    former_group_ids text[],
    encrypted_secret jsonb,
    CONSTRAINT client_api_keys_authority_ck CHECK (((authority_generation > 0) AND (revision > 0))),
    CONSTRAINT client_api_keys_daily_limit_usd_check CHECK ((daily_limit_usd >= (0)::numeric)),
    CONSTRAINT client_api_keys_digest_ck CHECK ((octet_length(key_digest) = 32)),
    CONSTRAINT client_api_keys_limits_ck CHECK (((max_concurrency >= 0) AND (requests_per_minute >= 0))),
    CONSTRAINT client_api_keys_owner_ck CHECK ((((tenant_id IS NULL) AND (user_id IS NULL) AND (account_group_id IS NULL) AND (wallet_tenant_id IS NULL) AND (quarantined_at IS NOT NULL) AND (NOT enabled)) OR ((tenant_id IS NOT NULL) AND (user_id IS NOT NULL) AND (account_group_id IS NOT NULL) AND (wallet_tenant_id IS NOT NULL) AND (wallet_tenant_id = tenant_id) AND (quarantined_at IS NULL) AND ((max_concurrency >= 1) AND (max_concurrency <= 10000)) AND ((requests_per_minute >= 1) AND (requests_per_minute <= 1000000))))),
    CONSTRAINT client_api_keys_prefix_ck CHECK (((octet_length(key_prefix) >= 3) AND (octet_length(key_prefix) <= 16))),
    CONSTRAINT client_api_keys_request_profiles_object CHECK ((jsonb_typeof(provider_request_profiles_json) = 'object'::text)),
    CONSTRAINT client_api_keys_revoked_ck CHECK (((revoked_at IS NULL) OR (NOT enabled))),
    CONSTRAINT client_api_keys_supersedes_ck CHECK (((supersedes_key_id IS NULL) OR (supersedes_key_id <> id))),
    CONSTRAINT client_api_keys_time_ck CHECK ((created_at <= updated_at)),
    CONSTRAINT client_api_keys_weekly_limit_usd_check CHECK ((weekly_limit_usd >= (0)::numeric))
);


--
-- Name: commerce_codes; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.commerce_codes (
    id uuid NOT NULL,
    code text NOT NULL,
    kind text NOT NULL,
    value bigint NOT NULL,
    plan_id uuid,
    plan_snapshot jsonb,
    max_uses integer NOT NULL,
    per_user integer NOT NULL,
    disabled boolean DEFAULT false NOT NULL,
    deleted boolean DEFAULT false NOT NULL,
    expires_at timestamp with time zone,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    notes text DEFAULT ''::text NOT NULL,
    revision bigint DEFAULT 1 NOT NULL,
    CONSTRAINT commerce_codes_check CHECK (((kind = 'subscription'::text) = (plan_id IS NOT NULL))),
    CONSTRAINT commerce_codes_check1 CHECK (((kind = 'subscription'::text) = (plan_snapshot IS NOT NULL))),
    CONSTRAINT commerce_codes_code_check CHECK ((length(code) >= 24)),
    CONSTRAINT commerce_codes_kind_check CHECK ((kind = ANY (ARRAY['balance'::text, 'concurrency'::text, 'subscription'::text, 'invitation'::text]))),
    CONSTRAINT commerce_codes_max_uses_check CHECK ((max_uses >= 0)),
    CONSTRAINT commerce_codes_per_user_check CHECK ((per_user > 0)),
    CONSTRAINT commerce_codes_value_check CHECK ((value >= 0))
);


--
-- Name: commerce_commands; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.commerce_commands (
    actor_id uuid NOT NULL,
    idempotency_key text NOT NULL,
    request jsonb NOT NULL,
    result jsonb NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL
);


--
-- Name: commerce_execution_charges; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.commerce_execution_charges (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    request_id text NOT NULL,
    key_id text NOT NULL,
    tenant_id uuid NOT NULL,
    user_id uuid NOT NULL,
    amount_usd numeric(20,10) NOT NULL,
    completed_at timestamp with time zone NOT NULL,
    state text DEFAULT 'pending'::text NOT NULL,
    subscription_id uuid,
    subscription_generation bigint,
    subscription_periods jsonb,
    CONSTRAINT commerce_execution_charges_amount_usd_check CHECK ((amount_usd > (0)::numeric)),
    CONSTRAINT commerce_execution_charges_check CHECK (((state = 'subscription'::text) = (subscription_id IS NOT NULL))),
    CONSTRAINT commerce_execution_charges_check1 CHECK ((((subscription_id IS NULL) AND (subscription_generation IS NULL) AND (subscription_periods IS NULL)) OR ((subscription_id IS NOT NULL) AND (subscription_generation > 0) AND (jsonb_typeof(subscription_periods) = 'object'::text)))),
    CONSTRAINT commerce_execution_charges_state_check CHECK ((state = ANY (ARRAY['pending'::text, 'subscription'::text, 'wallet'::text])))
);


--
-- Name: commerce_plans; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.commerce_plans (
    id uuid NOT NULL,
    revision bigint DEFAULT 1 NOT NULL,
    document jsonb NOT NULL,
    deleted boolean DEFAULT false NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT commerce_plans_document_check CHECK ((jsonb_typeof(document) = 'object'::text)),
    CONSTRAINT commerce_plans_revision_check CHECK ((revision > 0))
);


--
-- Name: order_display_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.order_display_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: commerce_purchases; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.commerce_purchases (
    id uuid NOT NULL,
    tenant_id uuid NOT NULL,
    user_id uuid NOT NULL,
    subscription_id uuid NOT NULL,
    amount_usd numeric(20,10) NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    display_id bigint DEFAULT nextval('public.order_display_id_seq'::regclass) NOT NULL,
    order_number text NOT NULL,
    CONSTRAINT commerce_purchases_amount_usd_check CHECK ((amount_usd > (0)::numeric))
);


--
-- Name: commerce_redemptions; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.commerce_redemptions (
    id uuid NOT NULL,
    code_id uuid NOT NULL,
    tenant_id uuid NOT NULL,
    user_id uuid NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    subscription_id uuid
);


--
-- Name: commerce_request_settlements; Type: VIEW; Schema: public; Owner: -
--

CREATE VIEW public.commerce_request_settlements AS
 SELECT billing_reservations.operation_id,
    billing_reservations.tenant_id,
    billing_reservations.user_id,
    billing_reservations.model_key_id,
    billing_reservations.state,
    billing_reservations.settled_usd
   FROM public.billing_reservations
UNION ALL
 SELECT c.request_id AS operation_id,
    c.tenant_id,
    c.user_id,
    c.key_id AS model_key_id,
        CASE
            WHEN (c.state = 'pending'::text) THEN 'reconciliation_required'::text
            ELSE 'settled'::text
        END AS state,
    c.amount_usd AS settled_usd
   FROM public.commerce_execution_charges c
  WHERE (NOT (EXISTS ( SELECT 1
           FROM public.billing_reservations r
          WHERE (r.operation_id = c.request_id))));


--
-- Name: commerce_subscription_charges; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.commerce_subscription_charges (
    operation_id text NOT NULL,
    subscription_id uuid NOT NULL,
    tenant_id uuid NOT NULL,
    amount_usd numeric(20,10) NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT commerce_subscription_charges_amount_usd_check CHECK ((amount_usd > (0)::numeric))
);


--
-- Name: commerce_subscriptions_display_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.commerce_subscriptions_display_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: commerce_subscriptions_display_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.commerce_subscriptions_display_id_seq OWNED BY public.commerce_subscriptions.display_id;


--
-- Name: confirmed_recharges; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.confirmed_recharges (
    id uuid NOT NULL,
    tenant_id uuid NOT NULL,
    amount_usd numeric(20,10) NOT NULL,
    paid_cny numeric(20,2) NOT NULL,
    created_at timestamp with time zone DEFAULT clock_timestamp() NOT NULL,
    CONSTRAINT confirmed_recharges_amount_usd_check CHECK ((amount_usd > (0)::numeric)),
    CONSTRAINT confirmed_recharges_paid_cny_check CHECK ((paid_cny > (0)::numeric))
);


--
-- Name: content_audit_notifications; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.content_audit_notifications (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    record_id uuid NOT NULL,
    attempts integer DEFAULT 0 NOT NULL,
    next_attempt_at timestamp with time zone DEFAULT clock_timestamp() NOT NULL,
    delivered_at timestamp with time zone
);


--
-- Name: content_audit_records; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.content_audit_records (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    request_id text NOT NULL,
    user_id uuid NOT NULL,
    stage text NOT NULL,
    hit boolean NOT NULL,
    record jsonb NOT NULL,
    expires_at timestamp with time zone NOT NULL,
    created_at timestamp with time zone DEFAULT clock_timestamp() NOT NULL,
    CONSTRAINT content_audit_records_stage_check CHECK ((stage = ANY (ARRAY['input'::text, 'output'::text])))
);


--
-- Name: content_audit_violations; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.content_audit_violations (
    request_id text NOT NULL,
    stage text NOT NULL,
    user_id uuid NOT NULL,
    created_at timestamp with time zone DEFAULT clock_timestamp() NOT NULL
);


--
-- Name: gemini_account_metadata; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.gemini_account_metadata (
    account_id text NOT NULL,
    channel_kind text NOT NULL,
    cloudaicompanion_project text,
    onboarding_state text DEFAULT 'pending'::text NOT NULL,
    google_one_ai_credits_available boolean DEFAULT false NOT NULL,
    google_one_ai_credit_balance bigint,
    action_required_verify_url text,
    last_quota_synced_at timestamp with time zone,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT gemini_account_metadata_channel_kind_check CHECK ((channel_kind = ANY (ARRAY['antigravity'::text, 'geminicli'::text]))),
    CONSTRAINT gemini_account_metadata_google_one_ai_credit_balance_check CHECK (((google_one_ai_credit_balance IS NULL) OR (google_one_ai_credit_balance >= 0))),
    CONSTRAINT gemini_account_metadata_onboarding_state_check CHECK ((onboarding_state = ANY (ARRAY['pending'::text, 'active'::text, 'failed'::text])))
);


--
-- Name: generated_image_jobs; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.generated_image_jobs (
    id uuid NOT NULL,
    owner_key_id text NOT NULL,
    status text NOT NULL,
    storage_revision bigint NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    expires_at timestamp with time zone DEFAULT (now() + '7 days'::interval) NOT NULL,
    result jsonb,
    object_keys text[] DEFAULT '{}'::text[] NOT NULL,
    error text,
    CONSTRAINT generated_image_jobs_check CHECK (((status = 'completed'::text) = (result IS NOT NULL))),
    CONSTRAINT generated_image_jobs_status_check CHECK ((status = ANY (ARRAY['running'::text, 'completed'::text, 'failed'::text])))
);


--
-- Name: generated_image_storage; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.generated_image_storage (
    singleton boolean DEFAULT true NOT NULL,
    revision bigint DEFAULT 0 NOT NULL,
    settings jsonb DEFAULT '{"bucket": "", "prefix": "images", "region": "auto", "enabled": false, "endpoint": "", "publicDomain": "", "forcePathStyle": true, "presignedExpiryHours": 24}'::jsonb NOT NULL,
    credentials jsonb,
    verified_revision bigint,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT generated_image_storage_singleton_check CHECK (singleton)
);


--
-- Name: identity_agreement_acceptances; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.identity_agreement_acceptances (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    user_id uuid NOT NULL,
    revision bigint NOT NULL,
    event text NOT NULL,
    accepted_at timestamp with time zone DEFAULT clock_timestamp() NOT NULL,
    CONSTRAINT identity_agreement_acceptances_event_check CHECK ((event = ANY (ARRAY['registration'::text, 'login'::text, 'oauth'::text])))
);


--
-- Name: identity_agreement_versions; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.identity_agreement_versions (
    revision bigint NOT NULL,
    document jsonb NOT NULL,
    created_at timestamp with time zone DEFAULT clock_timestamp() NOT NULL,
    CONSTRAINT identity_agreement_versions_revision_check CHECK ((revision > 0))
);


--
-- Name: identity_audit_events; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.identity_audit_events (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid,
    actor_kind text NOT NULL,
    actor_id uuid,
    session_id text,
    action text NOT NULL,
    target_kind text NOT NULL,
    target_id uuid,
    reason text,
    metadata jsonb DEFAULT '{}'::jsonb NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT identity_audit_events_actor_kind_ck CHECK ((actor_kind = ANY (ARRAY['customer_user'::text, 'management_principal'::text, 'model_key'::text, 'plugin'::text, 'system'::text, 'anonymous'::text]))),
    CONSTRAINT identity_audit_events_metadata_ck CHECK ((jsonb_typeof(metadata) = 'object'::text)),
    CONSTRAINT identity_audit_events_reason_ck CHECK (((reason IS NULL) OR ((octet_length(reason) >= 1) AND (octet_length(reason) <= 512))))
);


--
-- Name: identity_auth_budgets; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.identity_auth_budgets (
    scope text NOT NULL,
    bucket_digest bytea NOT NULL,
    window_start timestamp with time zone NOT NULL,
    attempts integer NOT NULL,
    CONSTRAINT identity_auth_budgets_attempts_ck CHECK (((attempts >= 1) AND (attempts <= 1001))),
    CONSTRAINT identity_auth_budgets_digest_ck CHECK ((octet_length(bucket_digest) = 32)),
    CONSTRAINT identity_auth_budgets_scope_ck CHECK ((scope = ANY (ARRAY['global'::text, 'network'::text, 'account'::text])))
);


--
-- Name: identity_external_identities; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.identity_external_identities (
    provider text NOT NULL,
    subject text NOT NULL,
    user_id uuid NOT NULL,
    CONSTRAINT identity_external_identities_provider_check CHECK ((provider = ANY (ARRAY['github'::text, 'google'::text, 'linuxdo'::text]))),
    CONSTRAINT identity_external_identities_subject_check CHECK (((octet_length(subject) >= 1) AND (octet_length(subject) <= 256)))
);


--
-- Name: identity_grant_requests; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.identity_grant_requests (
    id uuid NOT NULL,
    requester_id uuid NOT NULL,
    principal_id uuid NOT NULL,
    tenant_id uuid,
    role_id uuid NOT NULL,
    role_revision bigint NOT NULL,
    permissions text[] NOT NULL,
    reason text NOT NULL,
    status text DEFAULT 'pending'::text NOT NULL,
    expires_at timestamp with time zone NOT NULL,
    grant_expires_at timestamp with time zone,
    decision_by uuid,
    decision_reason text,
    decided_at timestamp with time zone,
    grant_id uuid,
    revision bigint DEFAULT 1 NOT NULL,
    created_at timestamp with time zone DEFAULT clock_timestamp() NOT NULL,
    CONSTRAINT identity_grant_requests_check CHECK (((expires_at > created_at) AND (expires_at <= (created_at + '24:00:00'::interval)))),
    CONSTRAINT identity_grant_requests_check1 CHECK (((grant_expires_at IS NULL) OR (grant_expires_at > created_at))),
    CONSTRAINT identity_grant_requests_decision_ck CHECK ((((status = 'pending'::text) AND (decision_by IS NULL) AND (decision_reason IS NULL) AND (decided_at IS NULL) AND (grant_id IS NULL)) OR ((status = ANY (ARRAY['approved'::text, 'rejected'::text])) AND (decision_by IS NOT NULL) AND (decision_by <> requester_id) AND (decision_reason IS NOT NULL) AND (decided_at IS NOT NULL) AND (decided_at < expires_at) AND (((status = 'approved'::text) AND (grant_id IS NOT NULL)) OR ((status = 'rejected'::text) AND (grant_id IS NULL)))) OR ((status = 'retired'::text) AND (decision_by IS NULL) AND (decision_reason IS NOT NULL) AND (decided_at IS NOT NULL) AND (grant_id IS NULL)))),
    CONSTRAINT identity_grant_requests_decision_reason_check CHECK (((octet_length(decision_reason) >= 1) AND (octet_length(decision_reason) <= 512))),
    CONSTRAINT identity_grant_requests_permissions_ck CHECK (((cardinality(permissions) >= 0) AND (cardinality(permissions) <= 12) AND ((cardinality(permissions) > 0) OR (status <> 'pending'::text)) AND (array_position(permissions, NULL::text) IS NULL) AND (permissions <@ ARRAY['identity.users.read'::text, 'identity.users.manage'::text, 'identity.keys.read'::text, 'identity.keys.manage'::text, 'security.settings.manage'::text, 'provider_accounts.read'::text, 'provider_accounts.manage'::text, 'models.execute'::text, 'usage.read'::text, 'billing.read'::text, 'billing.manage'::text, 'plugins.manage'::text]))),
    CONSTRAINT identity_grant_requests_reason_check CHECK (((octet_length(reason) >= 1) AND (octet_length(reason) <= 512))),
    CONSTRAINT identity_grant_requests_revision_check CHECK ((revision > 0)),
    CONSTRAINT identity_grant_requests_role_revision_check CHECK ((role_revision > 0)),
    CONSTRAINT identity_grant_requests_status_ck CHECK ((status = ANY (ARRAY['pending'::text, 'approved'::text, 'rejected'::text, 'retired'::text])))
);


--
-- Name: identity_grants; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.identity_grants (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    principal_id uuid NOT NULL,
    tenant_id uuid,
    permissions text[] NOT NULL,
    status text DEFAULT 'active'::text NOT NULL,
    expires_at timestamp with time zone,
    authority_generation bigint DEFAULT 1 NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT identity_grants_generation_ck CHECK ((authority_generation > 0)),
    CONSTRAINT identity_grants_permissions_ck CHECK ((((cardinality(permissions) > 0) OR (status = 'revoked'::text)) AND (array_position(permissions, NULL::text) IS NULL) AND (permissions <@ ARRAY['identity.users.read'::text, 'identity.users.manage'::text, 'identity.keys.read'::text, 'identity.keys.manage'::text, 'security.settings.manage'::text, 'provider_accounts.read'::text, 'provider_accounts.manage'::text, 'models.execute'::text, 'usage.read'::text, 'billing.read'::text, 'billing.manage'::text, 'plugins.manage'::text]))),
    CONSTRAINT identity_grants_status_ck CHECK ((status = ANY (ARRAY['active'::text, 'suspended'::text, 'revoked'::text]))),
    CONSTRAINT identity_grants_time_ck CHECK ((created_at <= updated_at))
);


--
-- Name: identity_lifecycle_challenges; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.identity_lifecycle_challenges (
    id uuid NOT NULL,
    purpose text NOT NULL,
    token_digest bytea NOT NULL,
    email_digest bytea NOT NULL,
    tenant_id uuid,
    user_id uuid,
    authority_generation bigint,
    encrypted_payload bytea NOT NULL,
    created_at timestamp with time zone DEFAULT clock_timestamp() NOT NULL,
    expires_at timestamp with time zone NOT NULL,
    consumed_at timestamp with time zone,
    CONSTRAINT identity_lifecycle_challenge_expiry_ck CHECK (((expires_at > created_at) AND (expires_at <= (created_at +
CASE
    WHEN (purpose = 'registration'::text) THEN '168:00:00'::interval
    ELSE '00:20:00'::interval
END)))),
    CONSTRAINT identity_lifecycle_challenge_owner_ck CHECK ((((purpose = 'registration'::text) AND (tenant_id IS NULL) AND (user_id IS NULL) AND (authority_generation IS NULL)) OR ((purpose = 'password_reset'::text) AND (tenant_id IS NOT NULL) AND (user_id IS NOT NULL) AND (authority_generation IS NOT NULL) AND (authority_generation > 0)))),
    CONSTRAINT identity_lifecycle_challenges_email_digest_check CHECK ((octet_length(email_digest) = 32)),
    CONSTRAINT identity_lifecycle_challenges_encrypted_payload_check CHECK (((octet_length(encrypted_payload) >= 29) AND (octet_length(encrypted_payload) <= 8192))),
    CONSTRAINT identity_lifecycle_challenges_purpose_check CHECK ((purpose = ANY (ARRAY['registration'::text, 'password_reset'::text]))),
    CONSTRAINT identity_lifecycle_challenges_token_digest_check CHECK ((octet_length(token_digest) = 32))
);


--
-- Name: identity_management_principals; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.identity_management_principals (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    username text NOT NULL,
    password_hash text NOT NULL,
    status text DEFAULT 'active'::text NOT NULL,
    revision bigint DEFAULT 1 NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT identity_management_principals_password_ck CHECK (((octet_length(password_hash) >= 1) AND (octet_length(password_hash) <= 1024))),
    CONSTRAINT identity_management_principals_revision_ck CHECK ((revision > 0)),
    CONSTRAINT identity_management_principals_status_ck CHECK ((status = ANY (ARRAY['active'::text, 'suspended'::text, 'revoked'::text]))),
    CONSTRAINT identity_management_principals_time_ck CHECK ((created_at <= updated_at)),
    CONSTRAINT identity_management_principals_username_ck CHECK (((octet_length(username) >= 1) AND (octet_length(username) <= 128) AND (username = btrim(username)) AND (username !~ '[[:cntrl:]]'::text)))
);


--
-- Name: identity_notification_outbox; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.identity_notification_outbox (
    id uuid NOT NULL,
    challenge_id uuid NOT NULL,
    encrypted_payload bytea NOT NULL,
    state text DEFAULT 'pending'::text NOT NULL,
    created_at timestamp with time zone DEFAULT clock_timestamp() NOT NULL,
    expires_at timestamp with time zone NOT NULL,
    attempts integer DEFAULT 0 NOT NULL,
    lease_id uuid,
    lease_until timestamp with time zone,
    delivered_at timestamp with time zone,
    next_attempt_at timestamp with time zone DEFAULT clock_timestamp() NOT NULL,
    CONSTRAINT identity_notification_outbox_attempts_check CHECK (((attempts >= 0) AND (attempts <= 5))),
    CONSTRAINT identity_notification_outbox_encrypted_payload_check CHECK (((octet_length(encrypted_payload) >= 29) AND (octet_length(encrypted_payload) <= 8192))),
    CONSTRAINT identity_notification_outbox_expiry_ck CHECK ((expires_at > created_at)),
    CONSTRAINT identity_notification_outbox_state_check CHECK ((state = ANY (ARRAY['pending'::text, 'cancelled'::text, 'expired'::text])))
);


--
-- Name: identity_oauth_attempts; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.identity_oauth_attempts (
    state_digest bytea NOT NULL,
    browser_digest bytea NOT NULL,
    encrypted bytea NOT NULL,
    expires_at timestamp with time zone DEFAULT (clock_timestamp() + '00:10:00'::interval) NOT NULL,
    CONSTRAINT identity_oauth_attempts_browser_digest_check CHECK ((octet_length(browser_digest) = 32)),
    CONSTRAINT identity_oauth_attempts_encrypted_check CHECK (((octet_length(encrypted) >= 29) AND (octet_length(encrypted) <= 8192))),
    CONSTRAINT identity_oauth_attempts_state_digest_check CHECK ((octet_length(state_digest) = 32))
);


--
-- Name: identity_profile_avatars; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.identity_profile_avatars (
    owner_id uuid NOT NULL,
    tenant_id uuid,
    user_id uuid,
    principal_id uuid,
    revision bigint DEFAULT 1 NOT NULL,
    image_png bytea,
    width integer,
    height integer,
    updated_at timestamp with time zone DEFAULT clock_timestamp() NOT NULL,
    CONSTRAINT identity_profile_avatars_image_ck CHECK ((((image_png IS NULL) AND (width IS NULL) AND (height IS NULL)) OR ((image_png IS NOT NULL) AND (width IS NOT NULL) AND (height IS NOT NULL) AND ((octet_length(image_png) >= 1) AND (octet_length(image_png) <= 307200)) AND ((width >= 1) AND (width <= 256)) AND ((height >= 1) AND (height <= 256))))),
    CONSTRAINT identity_profile_avatars_owner_ck CHECK ((((tenant_id IS NOT NULL) AND (user_id IS NOT NULL) AND (principal_id IS NULL) AND (owner_id = user_id)) OR ((tenant_id IS NULL) AND (user_id IS NULL) AND (principal_id IS NOT NULL) AND (owner_id = principal_id)))),
    CONSTRAINT identity_profile_avatars_revision_check CHECK ((revision > 0))
);


--
-- Name: identity_registration_policy; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.identity_registration_policy (
    singleton boolean DEFAULT true NOT NULL,
    revision bigint DEFAULT 1 NOT NULL,
    registration_enabled boolean DEFAULT false NOT NULL,
    verification_required boolean DEFAULT false NOT NULL,
    recovery_enabled boolean DEFAULT false NOT NULL,
    allowed_domains text[] DEFAULT '{}'::text[] NOT NULL,
    default_user_concurrency bigint DEFAULT 20 NOT NULL,
    default_user_rpm bigint DEFAULT 1200 NOT NULL,
    default_customer_concurrency bigint DEFAULT 100 NOT NULL,
    default_customer_rpm bigint DEFAULT 6000 NOT NULL,
    updated_at timestamp with time zone DEFAULT clock_timestamp() NOT NULL,
    enabled_providers text[] DEFAULT '{}'::text[] NOT NULL,
    gift_usd numeric(20,10) DEFAULT 0 NOT NULL,
    CONSTRAINT identity_registration_policy_default_customer_concurrency_check CHECK (((default_customer_concurrency >= 1) AND (default_customer_concurrency <= 100000))),
    CONSTRAINT identity_registration_policy_default_customer_rpm_check CHECK (((default_customer_rpm >= 1) AND (default_customer_rpm <= 10000000))),
    CONSTRAINT identity_registration_policy_default_user_concurrency_check CHECK (((default_user_concurrency >= 1) AND (default_user_concurrency <= 100000))),
    CONSTRAINT identity_registration_policy_default_user_rpm_check CHECK (((default_user_rpm >= 1) AND (default_user_rpm <= 10000000))),
    CONSTRAINT identity_registration_policy_domains_ck CHECK (((cardinality(allowed_domains) <= 100) AND (array_position(allowed_domains, NULL::text) IS NULL))),
    CONSTRAINT identity_registration_policy_gift_usd_check CHECK ((gift_usd >= (0)::numeric)),
    CONSTRAINT identity_registration_policy_revision_check CHECK ((revision > 0)),
    CONSTRAINT identity_registration_policy_singleton_check CHECK (singleton)
);


--
-- Name: identity_roles; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.identity_roles (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    name text NOT NULL,
    scope text NOT NULL,
    permissions text[] NOT NULL,
    revision bigint DEFAULT 1 NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT identity_roles_permissions_ck CHECK (((array_position(permissions, NULL::text) IS NULL) AND (permissions <@ ARRAY['identity.users.read'::text, 'identity.users.manage'::text, 'identity.keys.read'::text, 'identity.keys.manage'::text, 'security.settings.manage'::text, 'provider_accounts.read'::text, 'provider_accounts.manage'::text, 'models.execute'::text, 'usage.read'::text, 'billing.read'::text, 'billing.manage'::text, 'plugins.manage'::text]))),
    CONSTRAINT identity_roles_revision_ck CHECK ((revision > 0)),
    CONSTRAINT identity_roles_scope_ck CHECK ((scope = ANY (ARRAY['platform'::text, 'tenant'::text]))),
    CONSTRAINT identity_roles_time_ck CHECK ((created_at <= updated_at))
);


--
-- Name: identity_security_mutex; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.identity_security_mutex (
    id boolean DEFAULT true NOT NULL,
    CONSTRAINT identity_security_mutex_id_check CHECK (id)
);


--
-- Name: identity_sessions; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.identity_sessions (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    access_digest bytea NOT NULL,
    audience text NOT NULL,
    tenant_id uuid,
    user_id uuid,
    principal_id uuid,
    csrf_digest bytea NOT NULL,
    authority_generation bigint NOT NULL,
    expires_at timestamp with time zone NOT NULL,
    revoked_at timestamp with time zone,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    last_seen_at timestamp with time zone DEFAULT clock_timestamp() NOT NULL,
    step_up_at timestamp with time zone,
    is_admin_key boolean DEFAULT false NOT NULL,
    admin_key_hint text,
    CONSTRAINT identity_sessions_access_ck CHECK ((octet_length(access_digest) = 32)),
    CONSTRAINT identity_sessions_audience_ck CHECK ((audience = ANY (ARRAY['customer'::text, 'management'::text]))),
    CONSTRAINT identity_sessions_csrf_ck CHECK ((octet_length(csrf_digest) = 32)),
    CONSTRAINT identity_sessions_generation_ck CHECK ((authority_generation > 0)),
    CONSTRAINT identity_sessions_owner_ck CHECK ((((audience = 'customer'::text) AND (tenant_id IS NOT NULL) AND (user_id IS NOT NULL) AND (principal_id IS NULL)) OR ((audience = 'management'::text) AND (tenant_id IS NULL) AND (user_id IS NULL) AND (principal_id IS NOT NULL)))),
    CONSTRAINT identity_sessions_time_ck CHECK ((created_at < expires_at))
);


--
-- Name: identity_tenant_wallets; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.identity_tenant_wallets (
    tenant_id uuid NOT NULL,
    currency text DEFAULT 'USD'::text NOT NULL,
    balance_usd numeric(20,10) DEFAULT 0 NOT NULL,
    revision bigint DEFAULT 1 NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    held_usd numeric(20,10) DEFAULT 0 NOT NULL,
    CONSTRAINT identity_tenant_wallets_balance_ck CHECK ((balance_usd >= (0)::numeric)),
    CONSTRAINT identity_tenant_wallets_currency_ck CHECK ((currency = 'USD'::text)),
    CONSTRAINT identity_tenant_wallets_held_ck CHECK (((held_usd >= (0)::numeric) AND (balance_usd >= held_usd))),
    CONSTRAINT identity_tenant_wallets_revision_ck CHECK ((revision > 0)),
    CONSTRAINT identity_tenant_wallets_time_ck CHECK ((created_at <= updated_at))
);


--
-- Name: identity_tenants; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.identity_tenants (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    slug text NOT NULL,
    display_name text NOT NULL,
    status text DEFAULT 'active'::text NOT NULL,
    revision bigint DEFAULT 1 NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    max_concurrency bigint DEFAULT 100 NOT NULL,
    requests_per_minute bigint DEFAULT 6000 NOT NULL,
    CONSTRAINT identity_tenants_execution_limits_ck CHECK (((max_concurrency >= 1) AND (max_concurrency <= 100000) AND ((requests_per_minute >= 1) AND (requests_per_minute <= 10000000)))),
    CONSTRAINT identity_tenants_name_ck CHECK (((octet_length(display_name) >= 1) AND (octet_length(display_name) <= 160) AND (display_name = btrim(display_name)) AND (display_name !~ '[[:cntrl:]]'::text))),
    CONSTRAINT identity_tenants_revision_ck CHECK ((revision > 0)),
    CONSTRAINT identity_tenants_slug_ck CHECK (((octet_length(slug) >= 3) AND (octet_length(slug) <= 64) AND (slug = btrim(slug)) AND (slug ~ '^[a-z0-9][a-z0-9-]{1,62}[a-z0-9]$'::text))),
    CONSTRAINT identity_tenants_status_ck CHECK ((status = ANY (ARRAY['active'::text, 'suspended'::text, 'revoked'::text]))),
    CONSTRAINT identity_tenants_time_ck CHECK ((created_at <= updated_at))
);


--
-- Name: identity_users; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.identity_users (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    email text NOT NULL,
    password_hash text NOT NULL,
    display_name text NOT NULL,
    status text DEFAULT 'active'::text NOT NULL,
    revision bigint DEFAULT 1 NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    max_concurrency bigint DEFAULT 20 NOT NULL,
    requests_per_minute bigint DEFAULT 1200 NOT NULL,
    authority_generation bigint DEFAULT 1 NOT NULL,
    email_verified_at timestamp with time zone,
    notes text DEFAULT ''::text NOT NULL,
    limits_revision bigint DEFAULT 0 NOT NULL,
    display_id bigint NOT NULL,
    CONSTRAINT identity_users_authority_generation_ck CHECK ((authority_generation > 0)),
    CONSTRAINT identity_users_email_ck CHECK (((octet_length(email) >= 3) AND (octet_length(email) <= 320) AND (email = btrim(email)) AND (email = lower(email)) AND (email !~ '[[:cntrl:]]'::text))),
    CONSTRAINT identity_users_execution_limits_ck CHECK (((max_concurrency >= 1) AND (max_concurrency <= 100000) AND ((requests_per_minute >= 1) AND (requests_per_minute <= 10000000)))),
    CONSTRAINT identity_users_limits_revision_check CHECK ((limits_revision >= 0)),
    CONSTRAINT identity_users_name_ck CHECK (((octet_length(display_name) >= 1) AND (octet_length(display_name) <= 160) AND (display_name = btrim(display_name)) AND (display_name !~ '[[:cntrl:]]'::text))),
    CONSTRAINT identity_users_notes_ck CHECK (((octet_length(notes) <= 1000) AND (notes !~ '[\x01-\x08\x0B-\x1F\x7F]'::text))),
    CONSTRAINT identity_users_password_ck CHECK (((octet_length(password_hash) >= 1) AND (octet_length(password_hash) <= 1024))),
    CONSTRAINT identity_users_revision_ck CHECK ((revision > 0)),
    CONSTRAINT identity_users_status_ck CHECK ((status = ANY (ARRAY['active'::text, 'suspended'::text, 'revoked'::text]))),
    CONSTRAINT identity_users_time_ck CHECK ((created_at <= updated_at))
);


--
-- Name: identity_users_display_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.identity_users_display_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: identity_users_display_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.identity_users_display_id_seq OWNED BY public.identity_users.display_id;


--
-- Name: integration_mail_outbox; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.integration_mail_outbox (
    id uuid NOT NULL,
    email text NOT NULL,
    purpose text NOT NULL,
    variables jsonb NOT NULL,
    attempts integer DEFAULT 0 NOT NULL,
    lease uuid,
    next_attempt_at timestamp with time zone DEFAULT clock_timestamp() NOT NULL,
    delivered_at timestamp with time zone,
    campaign_id uuid,
    user_id uuid,
    skipped boolean DEFAULT false NOT NULL,
    failure text,
    CONSTRAINT mail_recipient_ck CHECK (((campaign_id IS NULL) = (user_id IS NULL)))
);


--
-- Name: legal_catalog_state; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.legal_catalog_state (
    singleton boolean DEFAULT true NOT NULL,
    revision bigint DEFAULT 1 NOT NULL,
    consent_set_id uuid,
    pending_review boolean DEFAULT false NOT NULL,
    CONSTRAINT legal_catalog_state_revision_check CHECK ((revision > 0)),
    CONSTRAINT legal_catalog_state_singleton_check CHECK (singleton)
);


--
-- Name: legal_consent_acceptances; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.legal_consent_acceptances (
    attempt_id uuid NOT NULL,
    user_id uuid NOT NULL,
    set_id uuid NOT NULL,
    locale text NOT NULL,
    channel text NOT NULL,
    accepted_at timestamp with time zone DEFAULT clock_timestamp() NOT NULL,
    CONSTRAINT legal_consent_acceptances_channel_check CHECK ((channel = ANY (ARRAY['login'::text, 'registration'::text, 'oauth'::text]))),
    CONSTRAINT legal_consent_acceptances_locale_check CHECK ((locale = ANY (ARRAY['zh'::text, 'en'::text])))
);


--
-- Name: legal_consent_set_items; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.legal_consent_set_items (
    set_id uuid NOT NULL,
    "position" integer NOT NULL,
    slug text NOT NULL,
    release_id uuid NOT NULL,
    CONSTRAINT legal_consent_set_items_position_check CHECK ((("position" >= 0) AND ("position" <= 9)))
);


--
-- Name: legal_consent_sets; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.legal_consent_sets (
    id uuid NOT NULL,
    published_xid xid8 DEFAULT pg_current_xact_id() NOT NULL,
    created_at timestamp with time zone DEFAULT transaction_timestamp() NOT NULL
);


--
-- Name: legal_document_drafts; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.legal_document_drafts (
    slug text NOT NULL,
    revision bigint NOT NULL,
    content jsonb NOT NULL,
    updated_by uuid,
    updated_at timestamp with time zone DEFAULT clock_timestamp() NOT NULL,
    CONSTRAINT legal_document_drafts_revision_check CHECK ((revision > 0))
);


--
-- Name: legal_document_releases; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.legal_document_releases (
    id uuid NOT NULL,
    slug text NOT NULL,
    category text NOT NULL,
    version text NOT NULL,
    content jsonb NOT NULL,
    content_sha256 bytea NOT NULL,
    search_text jsonb NOT NULL,
    published_by uuid NOT NULL,
    published_xid xid8 DEFAULT pg_current_xact_id() NOT NULL,
    published_at timestamp with time zone DEFAULT transaction_timestamp() NOT NULL,
    effective_at timestamp with time zone DEFAULT transaction_timestamp() NOT NULL,
    CONSTRAINT legal_document_releases_content_sha256_check CHECK ((octet_length(content_sha256) = 32))
);


--
-- Name: legal_documents; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.legal_documents (
    slug text NOT NULL,
    category text NOT NULL,
    "position" integer NOT NULL,
    current_release_id uuid,
    CONSTRAINT legal_documents_category_check CHECK (((length(category) >= 1) AND (length(category) <= 80))),
    CONSTRAINT legal_documents_position_check CHECK ((("position" >= 0) AND ("position" <= 1000))),
    CONSTRAINT legal_documents_slug_check CHECK (((length(slug) <= 80) AND (slug ~ '^[a-z0-9]+(-[a-z0-9]+)*$'::text)))
);


--
-- Name: legal_draft_revision; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.legal_draft_revision
    START WITH 2
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: legal_prior_agreement; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.legal_prior_agreement (
    document jsonb NOT NULL,
    revision bigint NOT NULL
);


--
-- Name: legal_publications; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.legal_publications (
    id uuid NOT NULL,
    principal_id uuid NOT NULL,
    idempotency_key text NOT NULL,
    expected_revision bigint NOT NULL,
    request jsonb NOT NULL,
    frozen_drafts jsonb NOT NULL,
    status text DEFAULT 'pending'::text NOT NULL,
    error text,
    lease_id uuid,
    lease_until timestamp with time zone,
    attempts integer DEFAULT 0 NOT NULL,
    created_at timestamp with time zone DEFAULT clock_timestamp() NOT NULL,
    CONSTRAINT legal_publications_attempts_check CHECK (((attempts >= 0) AND (attempts <= 3))),
    CONSTRAINT legal_publications_expected_revision_check CHECK ((expected_revision > 0)),
    CONSTRAINT legal_publications_status_check CHECK ((status = ANY (ARRAY['pending'::text, 'rendering'::text, 'published'::text, 'failed'::text])))
);


--
-- Name: legal_release_pdfs; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.legal_release_pdfs (
    release_id uuid NOT NULL,
    locale text NOT NULL,
    pdf_bytes bytea NOT NULL,
    sha256 bytea NOT NULL,
    CONSTRAINT legal_release_pdfs_locale_check CHECK ((locale = ANY (ARRAY['zh'::text, 'en'::text]))),
    CONSTRAINT legal_release_pdfs_pdf_bytes_check CHECK (((octet_length(pdf_bytes) >= 1) AND (octet_length(pdf_bytes) <= 5242880))),
    CONSTRAINT legal_release_pdfs_sha256_check CHECK ((octet_length(sha256) = 32))
);


--
-- Name: lottery_challenge_limits; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.lottery_challenge_limits (
    user_id uuid NOT NULL,
    window_start timestamp with time zone DEFAULT clock_timestamp() NOT NULL,
    attempts integer NOT NULL
);


--
-- Name: lottery_challenges; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.lottery_challenges (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    round_id bigint NOT NULL,
    user_id uuid NOT NULL,
    answer_digest bytea NOT NULL,
    expires_at timestamp with time zone DEFAULT (clock_timestamp() + '00:03:00'::interval) NOT NULL
);


--
-- Name: lottery_participants; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.lottery_participants (
    round_id bigint NOT NULL,
    user_id uuid NOT NULL,
    tenant_id uuid NOT NULL,
    joined_at timestamp with time zone DEFAULT clock_timestamp() NOT NULL
);


--
-- Name: lottery_rounds; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.lottery_rounds (
    id bigint NOT NULL,
    status text DEFAULT 'active'::text NOT NULL,
    reward_cents bigint NOT NULL,
    winner_count integer NOT NULL,
    participant_target integer NOT NULL,
    minimum_recharge_cents bigint NOT NULL,
    human_verification boolean NOT NULL,
    created_by uuid NOT NULL,
    idempotency_key text NOT NULL,
    created_at timestamp with time zone DEFAULT clock_timestamp() NOT NULL,
    drawn_at timestamp with time zone,
    CONSTRAINT lottery_rounds_check CHECK (((participant_target >= winner_count) AND (participant_target <= 100000))),
    CONSTRAINT lottery_rounds_check1 CHECK (((status = 'active'::text) = (drawn_at IS NULL))),
    CONSTRAINT lottery_rounds_minimum_recharge_cents_check CHECK (((minimum_recharge_cents >= 0) AND (minimum_recharge_cents <= 100000000))),
    CONSTRAINT lottery_rounds_reward_cents_check CHECK (((reward_cents >= 1) AND (reward_cents <= 1000000))),
    CONSTRAINT lottery_rounds_status_check CHECK ((status = ANY (ARRAY['active'::text, 'drawn'::text, 'cancelled'::text]))),
    CONSTRAINT lottery_rounds_winner_count_check CHECK (((winner_count >= 1) AND (winner_count <= 1000)))
);


--
-- Name: lottery_rounds_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.lottery_rounds_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: lottery_rounds_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.lottery_rounds_id_seq OWNED BY public.lottery_rounds.id;


--
-- Name: lottery_winners; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.lottery_winners (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    round_id bigint NOT NULL,
    user_id uuid NOT NULL,
    tenant_id uuid NOT NULL,
    reward_usd numeric(20,10) NOT NULL,
    CONSTRAINT lottery_winners_reward_usd_check CHECK ((reward_usd > (0)::numeric))
);


--
-- Name: mail_campaigns; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.mail_campaigns (
    id uuid NOT NULL,
    created_by uuid NOT NULL,
    announcement_id uuid,
    subject text NOT NULL,
    body text NOT NULL,
    audience jsonb NOT NULL,
    group_ids text[] NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    scheduled_at timestamp with time zone NOT NULL,
    expires_at timestamp with time zone,
    cancelled_at timestamp with time zone,
    CONSTRAINT mail_campaigns_body_check CHECK (((octet_length(body) >= 1) AND (octet_length(body) <= 100000))),
    CONSTRAINT mail_campaigns_subject_check CHECK ((((length(subject) >= 1) AND (length(subject) <= 160)) AND (subject !~ '[[:cntrl:]]'::text)))
);


--
-- Name: mail_delivery_status; Type: VIEW; Schema: public; Owner: -
--

CREATE VIEW public.mail_delivery_status AS
 SELECT o.id,
    o.campaign_id,
    o.email,
    o.attempts,
    o.failure,
    o.delivered_at,
        CASE
            WHEN (o.delivered_at IS NOT NULL) THEN 'sent'::text
            WHEN (o.skipped AND (o.failure = 'cancelled'::text)) THEN 'cancelled'::text
            WHEN o.skipped THEN 'skipped'::text
            WHEN ((o.lease IS NOT NULL) AND (o.next_attempt_at > now())) THEN 'sending'::text
            WHEN (o.attempts >= 12) THEN 'failed'::text
            WHEN ((c.cancelled_at IS NOT NULL) OR (c.expires_at <= now())) THEN 'cancelled'::text
            WHEN (o.attempts > 0) THEN 'retrying'::text
            ELSE 'pending'::text
        END AS status
   FROM (public.integration_mail_outbox o
     JOIN public.mail_campaigns c ON ((c.id = o.campaign_id)));


--
-- Name: mail_campaign_status; Type: VIEW; Schema: public; Owner: -
--

CREATE VIEW public.mail_campaign_status AS
 SELECT c.id,
    c.subject,
    c.created_at,
    c.scheduled_at,
    (c.audience ->> 'kind'::text) AS scope,
    n.total,
    n.sent,
    n.failed,
    n.skipped,
        CASE
            WHEN ((n.pending > 0) AND (c.scheduled_at > now())) THEN 'scheduled'::text
            WHEN (n.pending > 0) THEN 'sending'::text
            WHEN ((c.cancelled_at IS NOT NULL) OR (n.cancelled > 0)) THEN 'cancelled'::text
            WHEN (n.failed > 0) THEN 'failed'::text
            ELSE 'completed'::text
        END AS status
   FROM (public.mail_campaigns c
     JOIN LATERAL ( SELECT count(*) AS total,
            count(*) FILTER (WHERE (mail_delivery_status.status = 'sent'::text)) AS sent,
            count(*) FILTER (WHERE (mail_delivery_status.status = 'failed'::text)) AS failed,
            count(*) FILTER (WHERE (mail_delivery_status.status = 'skipped'::text)) AS skipped,
            count(*) FILTER (WHERE (mail_delivery_status.status = 'cancelled'::text)) AS cancelled,
            count(*) FILTER (WHERE (mail_delivery_status.status = ANY (ARRAY['sending'::text, 'pending'::text, 'retrying'::text]))) AS pending
           FROM public.mail_delivery_status
          WHERE (mail_delivery_status.campaign_id = c.id)) n ON (true));


--
-- Name: mail_opt_outs; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.mail_opt_outs (
    user_id uuid NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL
);


--
-- Name: mail_subscribers; Type: VIEW; Schema: public; Owner: -
--

CREATE VIEW public.mail_subscribers AS
 SELECT u.id,
    u.tenant_id,
    u.display_name,
    u.email
   FROM (public.identity_users u
     JOIN public.identity_tenants t ON ((t.id = u.tenant_id)))
  WHERE ((u.status = 'active'::text) AND (t.status = 'active'::text) AND (u.email ~ '^[^[:space:]@<>]+@[^[:space:]@<>]+[.][^[:space:]@<>]+$'::text) AND (NOT (EXISTS ( SELECT 1
           FROM public.mail_opt_outs o
          WHERE (o.user_id = u.id)))));


--
-- Name: management_test_datasets; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.management_test_datasets (
    id text NOT NULL,
    document jsonb NOT NULL,
    created_at timestamp with time zone DEFAULT clock_timestamp() NOT NULL,
    CONSTRAINT management_test_datasets_document_check CHECK (((jsonb_typeof(document) = 'object'::text) AND (octet_length((document)::text) <= 1048576))),
    CONSTRAINT management_test_datasets_id_check CHECK ((id = 'ui-preview'::text))
);


--
-- Name: model_key_audit_events; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.model_key_audit_events (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid,
    user_id uuid,
    actor_kind text NOT NULL,
    actor_id uuid NOT NULL,
    session_id uuid NOT NULL,
    action text NOT NULL,
    key_id text,
    account_group_id text,
    reason text,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT model_key_audit_events_actor_kind_check CHECK ((actor_kind = ANY (ARRAY['customer_user'::text, 'management_principal'::text])))
);


--
-- Name: model_key_command_receipts; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.model_key_command_receipts (
    actor_kind text NOT NULL,
    actor_id uuid NOT NULL,
    tenant_id uuid NOT NULL,
    user_id uuid NOT NULL,
    command text NOT NULL,
    idempotency_key text NOT NULL,
    fingerprint bytea NOT NULL,
    key_id text NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT model_key_command_receipts_actor_kind_check CHECK ((actor_kind = ANY (ARRAY['customer_user'::text, 'management_principal'::text]))),
    CONSTRAINT model_key_command_receipts_command_check CHECK ((command = ANY (ARRAY['create'::text, 'rotate'::text]))),
    CONSTRAINT model_key_command_receipts_fingerprint_check CHECK ((octet_length(fingerprint) = 32)),
    CONSTRAINT model_key_command_receipts_idempotency_key_check CHECK (((octet_length(idempotency_key) >= 1) AND (octet_length(idempotency_key) <= 128)))
);


--
-- Name: model_key_group_grants; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.model_key_group_grants (
    tenant_id uuid NOT NULL,
    user_id uuid NOT NULL,
    account_group_id text NOT NULL,
    granted boolean NOT NULL,
    revision bigint DEFAULT 1 NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT model_key_group_grants_revision_check CHECK ((revision > 0))
);


--
-- Name: model_key_migration_events; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.model_key_migration_events (
    key_id text NOT NULL,
    event text NOT NULL,
    former_name text NOT NULL,
    former_enabled boolean NOT NULL,
    former_group_ids text[] NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT model_key_migration_events_event_check CHECK ((event = 'quarantined_unassigned'::text))
);


--
-- Name: model_request_leases; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.model_request_leases (
    request_id text NOT NULL,
    lease_expires_at timestamp with time zone NOT NULL
);


--
-- Name: model_requests; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.model_requests (
    id text NOT NULL,
    client_api_key_ref text NOT NULL,
    operation text NOT NULL,
    client_transport text NOT NULL,
    requested_model_id text,
    provider_kind text,
    upstream_model_id text,
    service_tier text,
    provider_account_ref text,
    upstream_transport text,
    provider_observation_json jsonb,
    attempt_count integer DEFAULT 0 NOT NULL,
    upstream_send_state text DEFAULT 'not_sent'::text NOT NULL,
    downstream_committed_at timestamp with time zone,
    outcome text DEFAULT 'running'::text NOT NULL,
    client_status_code integer,
    upstream_status_code integer,
    client_response_id bytea,
    upstream_request_id text,
    upstream_response_id bytea,
    error_kind text,
    input_tokens bigint,
    output_tokens bigint,
    cached_input_tokens bigint,
    cache_write_input_tokens bigint,
    reasoning_output_tokens bigint,
    image_input_tokens bigint,
    image_output_tokens bigint,
    total_tokens bigint,
    image_generation_succeeded boolean,
    cost_source text DEFAULT 'unavailable'::text NOT NULL,
    cost_amount numeric(20,10),
    cost_currency text,
    request_kind text,
    image_generation_requested boolean DEFAULT false NOT NULL,
    started_at timestamp with time zone NOT NULL,
    recovery_lease_expires_at timestamp with time zone,
    completed_at timestamp with time zone,
    error_details text,
    continuation_affinity_hash text,
    continuation_requested boolean DEFAULT false NOT NULL,
    recovery_request_id text,
    recovered_at timestamp with time zone,
    recovery_attempt_count integer DEFAULT 0 NOT NULL,
    diagnostic_trace_json jsonb,
    billing_snapshot_json jsonb,
    request_observation_json jsonb NOT NULL,
    tenant_id uuid,
    user_id uuid,
    key_generation bigint,
    user_generation bigint,
    tenant_generation bigint,
    owns_client_admission boolean DEFAULT true NOT NULL,
    CONSTRAINT model_requests_account_ref_ck CHECK (((provider_account_ref IS NULL) OR ((octet_length(provider_account_ref) >= 1) AND (octet_length(provider_account_ref) <= 128)))),
    CONSTRAINT model_requests_billing_snapshot_json_check CHECK (((billing_snapshot_json IS NULL) OR (jsonb_typeof(billing_snapshot_json) = 'object'::text))),
    CONSTRAINT model_requests_client_ref_ck CHECK (((octet_length(client_api_key_ref) >= 1) AND (octet_length(client_api_key_ref) <= 128))),
    CONSTRAINT model_requests_continuation_hashes_ck CHECK (((continuation_affinity_hash IS NULL) OR (continuation_affinity_hash ~ '^[0-9a-f]{64}$'::text))),
    CONSTRAINT model_requests_cost_ck CHECK (((cost_source = ANY (ARRAY['provider_reported'::text, 'calculated'::text, 'unavailable'::text])) AND (((cost_source = 'unavailable'::text) AND (cost_amount IS NULL) AND (cost_currency IS NULL)) OR ((cost_source = ANY (ARRAY['provider_reported'::text, 'calculated'::text])) AND (cost_amount IS NOT NULL) AND (cost_amount >= (0)::numeric) AND (cost_currency ~ '^[A-Z]{3}$'::text))))),
    CONSTRAINT model_requests_diagnostic_trace_object CHECK (((diagnostic_trace_json IS NULL) OR (jsonb_typeof(diagnostic_trace_json) = 'object'::text))),
    CONSTRAINT model_requests_fact_completeness_ck CHECK (((cost_source = 'unavailable'::text) OR (cost_currency IS NOT NULL))),
    CONSTRAINT model_requests_identity_ck CHECK ((((tenant_id IS NULL) AND (user_id IS NULL) AND (key_generation IS NULL) AND (user_generation IS NULL) AND (tenant_generation IS NULL)) OR ((tenant_id IS NOT NULL) AND (user_id IS NOT NULL) AND (key_generation > 0) AND (key_generation IS NOT NULL) AND (user_generation IS NOT NULL) AND (tenant_generation IS NOT NULL) AND (user_generation > 0) AND (tenant_generation > 0)))),
    CONSTRAINT model_requests_image_generation_ck CHECK ((((NOT image_generation_requested) AND (image_generation_succeeded IS NULL)) OR (image_generation_requested AND (((outcome = 'running'::text) AND (image_generation_succeeded IS NULL)) OR ((outcome <> 'running'::text) AND (image_generation_succeeded IS NOT NULL)))))),
    CONSTRAINT model_requests_lifecycle_ck CHECK (((started_at <= recovery_lease_expires_at) AND (((outcome = 'running'::text) AND (completed_at IS NULL)) OR ((outcome <> 'running'::text) AND (completed_at IS NOT NULL) AND (completed_at >= started_at))))),
    CONSTRAINT model_requests_outcome_ck CHECK ((outcome = ANY (ARRAY['running'::text, 'succeeded'::text, 'failed'::text, 'cancelled'::text, 'incomplete'::text]))),
    CONSTRAINT model_requests_provider_observation_ck CHECK (((provider_observation_json IS NULL) OR (jsonb_typeof(provider_observation_json) = 'object'::text))),
    CONSTRAINT model_requests_recovery_ck CHECK ((recovery_attempt_count >= 0)),
    CONSTRAINT model_requests_revision_attempt_ck CHECK ((attempt_count >= 0)),
    CONSTRAINT model_requests_send_state_ck CHECK (((upstream_send_state = ANY (ARRAY['not_sent'::text, 'sent'::text, 'ambiguous'::text])) AND (((attempt_count = 0) AND (upstream_send_state = 'not_sent'::text)) OR ((attempt_count > 0) AND (provider_kind IS NOT NULL) AND (provider_account_ref IS NOT NULL) AND (upstream_transport IS NOT NULL))))),
    CONSTRAINT model_requests_service_tier_ck CHECK (((service_tier IS NULL) OR ((octet_length(service_tier) >= 1) AND (octet_length(service_tier) <= 64) AND (service_tier !~ '[[:cntrl:]]'::text)))),
    CONSTRAINT model_requests_status_ck CHECK ((((client_status_code IS NULL) OR ((client_status_code >= 100) AND (client_status_code <= 599))) AND ((upstream_status_code IS NULL) OR ((upstream_status_code >= 100) AND (upstream_status_code <= 599))))),
    CONSTRAINT model_requests_tokens_ck CHECK ((((input_tokens IS NULL) OR (input_tokens >= 0)) AND ((output_tokens IS NULL) OR (output_tokens >= 0)) AND ((cached_input_tokens IS NULL) OR (cached_input_tokens >= 0)) AND ((cache_write_input_tokens IS NULL) OR (cache_write_input_tokens >= 0)) AND ((reasoning_output_tokens IS NULL) OR (reasoning_output_tokens >= 0)) AND ((image_input_tokens IS NULL) OR (image_input_tokens >= 0)) AND ((image_output_tokens IS NULL) OR (image_output_tokens >= 0)) AND ((total_tokens IS NULL) OR (total_tokens >= 0))))
);


--
-- Name: model_request_observations; Type: VIEW; Schema: public; Owner: -
--

CREATE VIEW public.model_request_observations AS
 SELECT mr.id,
    mr.client_api_key_ref,
    mr.operation,
    mr.client_transport,
    mr.requested_model_id,
    mr.provider_kind,
    mr.upstream_model_id,
    mr.service_tier,
    mr.provider_account_ref,
    mr.upstream_transport,
    mr.provider_observation_json,
    mr.attempt_count,
    mr.upstream_send_state,
    mr.downstream_committed_at,
    mr.outcome,
    mr.client_status_code,
    mr.upstream_status_code,
    mr.client_response_id,
    mr.upstream_request_id,
    mr.upstream_response_id,
    mr.error_kind,
    mr.input_tokens,
    mr.output_tokens,
    mr.cached_input_tokens,
    mr.cache_write_input_tokens,
    mr.reasoning_output_tokens,
    mr.image_input_tokens,
    mr.image_output_tokens,
    mr.total_tokens,
    mr.image_generation_succeeded,
    mr.cost_source,
    mr.cost_amount,
    mr.cost_currency,
    mr.request_kind,
    mr.image_generation_requested,
    mr.started_at,
    mr.recovery_lease_expires_at,
    mr.completed_at,
    mr.error_details,
    mr.continuation_affinity_hash,
    mr.continuation_requested,
    mr.recovery_request_id,
    mr.recovered_at,
    mr.recovery_attempt_count,
    mr.diagnostic_trace_json,
    mr.billing_snapshot_json,
    mr.request_observation_json,
    COALESCE(lease.lease_expires_at, mr.recovery_lease_expires_at) AS effective_recovery_lease_expires_at,
    ((mr.request_observation_json #>> '{request,configRevision}'::text[]))::bigint AS config_revision,
    (mr.request_observation_json #>> '{request,protocol}'::text[]) AS protocol,
    (mr.request_observation_json #>> '{request,endpoint}'::text[]) AS endpoint,
    (mr.request_observation_json #>> '{account,name}'::text[]) AS provider_account_name_snapshot,
    (mr.request_observation_json #>> '{account,email}'::text[]) AS provider_account_email_snapshot,
    (mr.request_observation_json #>> '{account,authenticationKind}'::text[]) AS provider_account_authentication_kind_snapshot,
    (mr.request_observation_json #>> '{routing,scope}'::text[]) AS routing_scope,
    ARRAY( SELECT jsonb_array_elements_text((mr.request_observation_json #> '{routing,groupRefs}'::text[])) AS jsonb_array_elements_text) AS routing_group_refs,
    (mr.request_observation_json #> '{routing,groupNamesSnapshot}'::text[]) AS routing_group_names_snapshot,
    (mr.request_observation_json #>> '{error,providerErrorCode}'::text[]) AS provider_error_code,
    (mr.request_observation_json #>> '{error,message}'::text[]) AS error_message,
    ((mr.request_observation_json #>> '{error,retryAfterMs}'::text[]))::bigint AS retry_after_ms,
    ((mr.request_observation_json #>> '{request,clientIp}'::text[]))::inet AS client_ip,
    (mr.request_observation_json #>> '{request,userAgent}'::text[]) AS user_agent,
    (mr.request_observation_json #>> '{request,reasoningEffort}'::text[]) AS reasoning_effort,
    (mr.request_observation_json #>> '{request,reasoningPreset}'::text[]) AS reasoning_preset,
    (mr.request_observation_json #>> '{request,subagentKind}'::text[]) AS subagent_kind,
    ((mr.request_observation_json #>> '{request,compact}'::text[]))::boolean AS compact,
    measured.transport_decision_wait_ms,
    measured.connect_ms,
    measured.headers_ms,
    measured.first_event_ms,
    measured.first_reasoning_ms,
    measured.first_text_ms,
    measured.first_token_ms,
    measured.latency_ms,
    measured.provider_processing_ms,
    measured.admission_decision_ms,
    measured.account_selection_wait_ms,
    measured.capacity_used_slots,
    measured.capacity_total_slots,
    (mr.request_observation_json #>> '{transport,httpVersion}'::text[]) AS http_version,
    (mr.request_observation_json #>> '{transport,websocketPool}'::text[]) AS websocket_pool,
    (mr.request_observation_json #>> '{transport,connection,id}'::text[]) AS upstream_connection_id,
    (mr.request_observation_json #>> '{transport,connection,exitReason}'::text[]) AS upstream_connection_exit_reason,
    ((mr.request_observation_json #>> '{transport,connection,ageMs}'::text[]))::bigint AS upstream_connection_age_ms,
    ((mr.request_observation_json #>> '{transport,connection,idleMs}'::text[]))::bigint AS upstream_connection_idle_ms,
    (mr.request_observation_json #>> '{response,responseModel}'::text[]) AS upstream_response_model,
    (mr.request_observation_json #>> '{continuation,previousResponseIdHash}'::text[]) AS continuation_previous_response_id_hash,
    (mr.request_observation_json #>> '{continuation,unavailableReason}'::text[]) AS continuation_unavailable_reason,
    ((mr.request_observation_json #>> '{recovery,retryDelayMs}'::text[]))::bigint AS recovery_retry_delay_ms,
    ((mr.request_observation_json #>> '{recovery,totalLatencyMs}'::text[]))::bigint AS recovery_total_latency_ms,
    ((mr.request_observation_json #>> '{timings,upstream,apiOverheadMs}'::text[]))::double precision AS upstream_api_overhead_ms,
    ((mr.request_observation_json #>> '{timings,upstream,engineMs}'::text[]))::double precision AS upstream_engine_ms,
    ((mr.request_observation_json #>> '{timings,upstream,engineIapiTtftMs}'::text[]))::double precision AS upstream_engine_iapi_ttft_ms,
    ((mr.request_observation_json #>> '{timings,upstream,engineServiceTtftMs}'::text[]))::double precision AS upstream_engine_service_ttft_ms,
    ((mr.request_observation_json #>> '{timings,upstream,engineIapiTbtMs}'::text[]))::double precision AS upstream_engine_iapi_tbt_ms,
    ((mr.request_observation_json #>> '{timings,upstream,engineServiceTbtMs}'::text[]))::double precision AS upstream_engine_service_tbt_ms,
    measured.upstream_response_ms,
    (mr.request_observation_json #>> '{request,clientApiKeyNameSnapshot}'::text[]) AS client_api_key_name_snapshot,
    (mr.request_observation_json #>> '{account,planTypeSnapshot}'::text[]) AS provider_account_plan_type_snapshot,
    (mr.request_observation_json #>> '{account,notesSnapshot}'::text[]) AS provider_account_notes_snapshot
   FROM ((public.model_requests mr
     LEFT JOIN public.model_request_leases lease ON ((lease.request_id = mr.id)))
     CROSS JOIN LATERAL ( SELECT ((mr.request_observation_json #>> '{timings,local,transportDecisionWaitMs}'::text[]))::bigint AS transport_decision_wait_ms,
            ((mr.request_observation_json #>> '{timings,local,connectMs}'::text[]))::bigint AS connect_ms,
            ((mr.request_observation_json #>> '{timings,local,headersMs}'::text[]))::bigint AS headers_ms,
            ((mr.request_observation_json #>> '{timings,local,firstEventMs}'::text[]))::bigint AS first_event_ms,
            ((mr.request_observation_json #>> '{timings,local,firstReasoningMs}'::text[]))::bigint AS first_reasoning_ms,
            ((mr.request_observation_json #>> '{timings,local,firstTextMs}'::text[]))::bigint AS first_text_ms,
            ((mr.request_observation_json #>> '{timings,local,firstTokenMs}'::text[]))::bigint AS first_token_ms,
            ((mr.request_observation_json #>> '{timings,local,latencyMs}'::text[]))::bigint AS latency_ms,
            ((mr.request_observation_json #>> '{timings,upstream,processingMs}'::text[]))::bigint AS provider_processing_ms,
            ((mr.request_observation_json #>> '{scheduling,admissionDecisionMs}'::text[]))::bigint AS admission_decision_ms,
            ((mr.request_observation_json #>> '{scheduling,accountSelectionWaitMs}'::text[]))::bigint AS account_selection_wait_ms,
            ((mr.request_observation_json #>> '{scheduling,capacityUsedSlots}'::text[]))::bigint AS capacity_used_slots,
            ((mr.request_observation_json #>> '{scheduling,capacityTotalSlots}'::text[]))::bigint AS capacity_total_slots,
            ((mr.request_observation_json #>> '{timings,upstream,responseMs}'::text[]))::bigint AS upstream_response_ms) measured);


--
-- Name: ops_events; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.ops_events (
    id text NOT NULL,
    model_request_id text,
    attempt_index integer,
    level text NOT NULL,
    component text NOT NULL,
    operation text NOT NULL,
    provider_kind text,
    provider_account_ref text,
    provider_account_name_snapshot text,
    provider_account_email_snapshot text,
    provider_account_authentication_kind_snapshot text,
    upstream_model_id text,
    failure_kind text NOT NULL,
    status_code integer,
    provider_error_code text,
    retry_after_ms bigint,
    upstream_request_id text,
    latency_ms bigint,
    message text NOT NULL,
    created_at timestamp with time zone NOT NULL,
    upstream_send_state text,
    error_details text,
    provider_account_plan_type_snapshot text,
    CONSTRAINT ops_events_account_ref_ck CHECK (((provider_account_ref IS NULL) OR ((octet_length(provider_account_ref) >= 1) AND (octet_length(provider_account_ref) <= 128)))),
    CONSTRAINT ops_events_level_ck CHECK ((level = ANY (ARRAY['warning'::text, 'error'::text]))),
    CONSTRAINT ops_events_request_attempt_ck CHECK ((((model_request_id IS NULL) AND (attempt_index IS NULL)) OR ((model_request_id IS NOT NULL) AND (attempt_index IS NOT NULL) AND (attempt_index > 0)))),
    CONSTRAINT ops_events_upstream_send_state_ck CHECK (((upstream_send_state IS NULL) OR (upstream_send_state = ANY (ARRAY['not_sent'::text, 'sent'::text, 'ambiguous'::text])))),
    CONSTRAINT ops_events_values_ck CHECK ((((status_code IS NULL) OR ((status_code >= 100) AND (status_code <= 599))) AND ((retry_after_ms IS NULL) OR (retry_after_ms >= 0)) AND ((latency_ms IS NULL) OR (latency_ms >= 0))))
);


--
-- Name: outbound_proxies; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.outbound_proxies (
    id text NOT NULL,
    name text NOT NULL,
    proxy_url text NOT NULL,
    revision bigint DEFAULT 1 NOT NULL,
    last_test_at timestamp with time zone,
    last_test_success boolean,
    last_test_latency_ms bigint,
    last_test_ip text,
    last_test_message text,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    location_country text,
    location_region text,
    location_city text,
    location_timezone text,
    last_test_ipv4 text,
    last_test_ipv6 text,
    auto_location boolean DEFAULT false NOT NULL,
    detected_location_json jsonb,
    last_location_detection_json jsonb DEFAULT '{"status": "notRequested"}'::jsonb NOT NULL,
    enabled boolean DEFAULT true NOT NULL,
    max_websocket_connections bigint DEFAULT 0 NOT NULL,
    ip_family text DEFAULT 'auto'::text NOT NULL,
    CONSTRAINT outbound_proxies_ip_family_check CHECK ((ip_family = ANY (ARRAY['auto'::text, 'ipv4_only'::text, 'ipv6_only'::text]))),
    CONSTRAINT outbound_proxies_location_complete CHECK (((num_nonnulls(location_country, location_region, location_city, location_timezone) = 0) OR ((num_nonnulls(location_country, location_region, location_city, location_timezone) = 4) AND (location_country ~ '^[A-Z]{2}$'::text) AND ((char_length(btrim(location_region)) >= 1) AND (char_length(btrim(location_region)) <= 128)) AND ((char_length(btrim(location_city)) >= 1) AND (char_length(btrim(location_city)) <= 128)) AND (char_length(location_timezone) > 0)))),
    CONSTRAINT outbound_proxies_max_websocket_connections_check CHECK (((max_websocket_connections >= 0) AND (max_websocket_connections <= '4294967295'::bigint))),
    CONSTRAINT outbound_proxies_name_check CHECK (((char_length(name) >= 1) AND (char_length(name) <= 100))),
    CONSTRAINT outbound_proxies_revision_check CHECK ((revision > 0))
);


--
-- Name: payment_orders; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.payment_orders (
    id uuid NOT NULL,
    tenant_id uuid NOT NULL,
    user_id uuid NOT NULL,
    idempotency_key uuid NOT NULL,
    amount_cny numeric(20,2) NOT NULL,
    fee_cny numeric(20,2) NOT NULL,
    credit_usd numeric(20,10) NOT NULL,
    status text DEFAULT 'pending'::text NOT NULL,
    app_id text NOT NULL,
    seller_id text NOT NULL,
    settings_revision bigint NOT NULL,
    provider_config jsonb NOT NULL,
    credentials jsonb NOT NULL,
    checkout jsonb,
    trade_no text,
    created_at timestamp with time zone DEFAULT clock_timestamp() NOT NULL,
    expires_at timestamp with time zone NOT NULL,
    paid_at timestamp with time zone,
    cancelled_at timestamp with time zone,
    cancellation_requested_at timestamp with time zone,
    notified_at timestamp with time zone,
    plan_snapshot jsonb,
    subscription_id uuid,
    display_id bigint DEFAULT nextval('public.order_display_id_seq'::regclass) NOT NULL,
    order_number text NOT NULL,
    CONSTRAINT payment_order_product CHECK ((((plan_snapshot IS NULL) AND (credit_usd > (0)::numeric) AND (subscription_id IS NULL)) OR ((plan_snapshot IS NOT NULL) AND (jsonb_typeof(plan_snapshot) = 'object'::text) AND (plan_snapshot ?& ARRAY['id'::text, 'revision'::text, 'priceCents'::text, 'days'::text, 'name'::text]) AND (credit_usd = (0)::numeric) AND ((status = 'paid'::text) = (subscription_id IS NOT NULL))))),
    CONSTRAINT payment_orders_amount_cny_check CHECK ((amount_cny > (0)::numeric)),
    CONSTRAINT payment_orders_fee_cny_check CHECK ((fee_cny >= (0)::numeric)),
    CONSTRAINT payment_orders_status_check CHECK ((status = ANY (ARRAY['pending'::text, 'paid'::text, 'cancelled'::text, 'expired'::text, 'failed'::text])))
);


--
-- Name: plugin_account_group_resources; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.plugin_account_group_resources (
    instance_id uuid NOT NULL,
    resource_key text NOT NULL,
    group_id text NOT NULL,
    CONSTRAINT plugin_account_group_resources_resource_key_check CHECK ((resource_key ~ '^[a-z0-9][a-z0-9_.-]{0,63}$'::text))
);


--
-- Name: plugin_artifact_credentials; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.plugin_artifact_credentials (
    artifact_sha256 text NOT NULL,
    credential_id uuid NOT NULL
);


--
-- Name: plugin_artifact_platforms; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.plugin_artifact_platforms (
    plugin_id text NOT NULL,
    version text NOT NULL,
    platform text NOT NULL,
    artifact_sha256 text NOT NULL
);


--
-- Name: plugin_artifacts; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.plugin_artifacts (
    sha256 text NOT NULL,
    plugin_id text NOT NULL,
    version text NOT NULL,
    metadata_json jsonb NOT NULL,
    source_json jsonb NOT NULL,
    outbound_proxy_id text,
    archive bytea NOT NULL,
    installed_at timestamp with time zone DEFAULT now() NOT NULL,
    accepted_at timestamp with time zone,
    CONSTRAINT plugin_artifacts_archive_check CHECK (((octet_length(archive) >= 1) AND (octet_length(archive) <= 33554432))),
    CONSTRAINT plugin_artifacts_metadata_json_check CHECK ((jsonb_typeof(metadata_json) = 'object'::text)),
    CONSTRAINT plugin_artifacts_sha256_check CHECK ((sha256 ~ '^[0-9a-f]{64}$'::text)),
    CONSTRAINT plugin_artifacts_source_json_check CHECK ((jsonb_typeof(source_json) = 'object'::text)),
    CONSTRAINT plugin_artifacts_version_check CHECK (((length(version) >= 1) AND (length(version) <= 128)))
);


--
-- Name: plugin_client_api_key_resources; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.plugin_client_api_key_resources (
    instance_id uuid NOT NULL,
    resource_key text NOT NULL,
    key_id text NOT NULL,
    CONSTRAINT plugin_client_api_key_resources_resource_key_check CHECK ((resource_key ~ '^[a-z0-9][a-z0-9_.-]{0,63}$'::text))
);


--
-- Name: plugin_instance_secrets; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.plugin_instance_secrets (
    instance_id uuid NOT NULL,
    secrets_json jsonb NOT NULL,
    CONSTRAINT plugin_instance_secrets_secrets_json_check CHECK (((jsonb_typeof(secrets_json) = 'object'::text) AND (octet_length((secrets_json)::text) <= 65536)))
);


--
-- Name: plugin_instances; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.plugin_instances (
    id uuid NOT NULL,
    artifact_sha256 text NOT NULL,
    name text NOT NULL,
    enabled boolean NOT NULL,
    configuration_json jsonb NOT NULL,
    bindings_json jsonb NOT NULL,
    revision bigint NOT NULL,
    CONSTRAINT plugin_instances_bindings_json_check CHECK ((jsonb_typeof(bindings_json) = 'array'::text)),
    CONSTRAINT plugin_instances_configuration_json_check CHECK (((jsonb_typeof(configuration_json) = 'object'::text) AND (octet_length((configuration_json)::text) <= 65536))),
    CONSTRAINT plugin_instances_name_check CHECK (((length(name) >= 1) AND (length(name) <= 128))),
    CONSTRAINT plugin_instances_revision_check CHECK ((revision > 0))
);


--
-- Name: plugin_source_credentials; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.plugin_source_credentials (
    id uuid NOT NULL,
    info_json jsonb NOT NULL,
    secret_json jsonb NOT NULL,
    CONSTRAINT plugin_source_credentials_info_json_check CHECK ((jsonb_typeof(info_json) = 'object'::text)),
    CONSTRAINT plugin_source_credentials_secret_json_check CHECK ((jsonb_typeof(secret_json) = 'object'::text))
);


--
-- Name: plugin_state_generations; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.plugin_state_generations (
    id uuid NOT NULL,
    transition_id uuid,
    instance_id uuid NOT NULL,
    namespace text NOT NULL,
    artifact_sha256 text NOT NULL,
    schema_version bigint NOT NULL,
    schema_sha256 text NOT NULL,
    maximum_records bigint NOT NULL,
    maximum_bytes bigint NOT NULL,
    maximum_value_bytes bigint NOT NULL,
    instance_revision bigint NOT NULL,
    fence uuid NOT NULL,
    status text NOT NULL,
    source_generation_id uuid,
    next_record_version bigint DEFAULT 1 NOT NULL,
    record_count bigint DEFAULT 0 NOT NULL,
    total_bytes bigint DEFAULT 0 NOT NULL,
    migration_cursor text,
    migration_complete boolean DEFAULT false NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    promoted_at timestamp with time zone,
    CONSTRAINT plugin_state_generations_check CHECK (((maximum_value_bytes >= 1) AND (maximum_value_bytes <= 262144) AND (maximum_value_bytes <= maximum_bytes))),
    CONSTRAINT plugin_state_generations_check1 CHECK (((record_count >= 0) AND (record_count <= maximum_records))),
    CONSTRAINT plugin_state_generations_check2 CHECK (((total_bytes >= 0) AND (total_bytes <= maximum_bytes))),
    CONSTRAINT plugin_state_generations_check3 CHECK (((source_generation_id IS NULL) OR (source_generation_id <> id))),
    CONSTRAINT plugin_state_generations_check4 CHECK ((((status = 'staging'::text) AND (transition_id IS NOT NULL)) OR ((status = 'active'::text) AND (transition_id IS NULL) AND (source_generation_id IS NULL) AND (migration_cursor IS NULL) AND migration_complete AND (promoted_at IS NOT NULL)))),
    CONSTRAINT plugin_state_generations_instance_revision_check CHECK ((instance_revision > 0)),
    CONSTRAINT plugin_state_generations_maximum_bytes_check CHECK (((maximum_bytes >= 1) AND (maximum_bytes <= 16777216))),
    CONSTRAINT plugin_state_generations_maximum_records_check CHECK (((maximum_records >= 1) AND (maximum_records <= 10000))),
    CONSTRAINT plugin_state_generations_namespace_check CHECK ((namespace ~ '^[a-z][a-z0-9_.-]{0,63}$'::text)),
    CONSTRAINT plugin_state_generations_next_record_version_check CHECK ((next_record_version > 0)),
    CONSTRAINT plugin_state_generations_schema_sha256_check CHECK ((schema_sha256 ~ '^[0-9a-f]{64}$'::text)),
    CONSTRAINT plugin_state_generations_schema_version_check CHECK (((schema_version >= 1) AND (schema_version <= '4294967295'::bigint))),
    CONSTRAINT plugin_state_generations_status_check CHECK ((status = ANY (ARRAY['staging'::text, 'active'::text])))
);


--
-- Name: plugin_state_records; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.plugin_state_records (
    generation_id uuid NOT NULL,
    state_key text NOT NULL COLLATE pg_catalog."C",
    value_json jsonb NOT NULL,
    value_bytes bigint NOT NULL,
    record_version bigint NOT NULL,
    CONSTRAINT plugin_state_records_record_version_check CHECK ((record_version > 0)),
    CONSTRAINT plugin_state_records_state_key_check CHECK (((length(state_key) >= 1) AND (length(state_key) <= 256) AND (octet_length(state_key) <= 512) AND (state_key !~ '[[:cntrl:]]'::text))),
    CONSTRAINT plugin_state_records_value_bytes_check CHECK (((value_bytes >= 1) AND (value_bytes <= 262144)))
);


--
-- Name: plugin_update_sources; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.plugin_update_sources (
    plugin_id text NOT NULL,
    source_json jsonb NOT NULL,
    policy_json jsonb DEFAULT '{"kind": "manual"}'::jsonb NOT NULL,
    outbound_proxy_id text,
    CONSTRAINT plugin_update_sources_plugin_id_check CHECK (((octet_length(plugin_id) <= 64) AND (plugin_id ~ '^[a-z0-9]([a-z0-9-]*[a-z0-9])?[.][a-z0-9]([a-z0-9-]*[a-z0-9])?$'::text))),
    CONSTRAINT plugin_update_sources_policy_json_check CHECK ((jsonb_typeof(policy_json) = 'object'::text)),
    CONSTRAINT plugin_update_sources_source_json_check CHECK ((jsonb_typeof(source_json) = 'object'::text))
);


--
-- Name: plugin_version_configurations; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.plugin_version_configurations (
    instance_id uuid NOT NULL,
    artifact_sha256 text NOT NULL,
    configuration_json jsonb NOT NULL,
    secrets_json jsonb NOT NULL,
    bindings_json jsonb NOT NULL,
    CONSTRAINT plugin_version_configurations_bindings_json_check CHECK ((jsonb_typeof(bindings_json) = 'array'::text)),
    CONSTRAINT plugin_version_configurations_configuration_json_check CHECK ((jsonb_typeof(configuration_json) = 'object'::text)),
    CONSTRAINT plugin_version_configurations_secrets_json_check CHECK ((jsonb_typeof(secrets_json) = 'object'::text))
);


--
-- Name: provider_accounts; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.provider_accounts (
    id text NOT NULL,
    provider_kind text NOT NULL,
    name text NOT NULL,
    email text,
    upstream_user_id text,
    upstream_account_id text,
    plan_type text,
    authentication_kind text NOT NULL,
    provider_credentials_json jsonb NOT NULL,
    credential_revision bigint DEFAULT 1 NOT NULL,
    has_refresh_token boolean NOT NULL,
    access_token_expires_at timestamp with time zone,
    next_refresh_at timestamp with time zone,
    enabled boolean DEFAULT true NOT NULL,
    credential_state text DEFAULT 'unknown'::text NOT NULL,
    provider_quota_json jsonb,
    last_error_message text,
    credential_observed_at timestamp with time zone NOT NULL,
    quota_observed_at timestamp with time zone,
    created_at timestamp with time zone NOT NULL,
    updated_at timestamp with time zone NOT NULL,
    quota_access_state text DEFAULT 'unknown'::text NOT NULL,
    quota_evidence text,
    quota_access_observed_at timestamp with time zone,
    quota_reset_at timestamp with time zone,
    last_error_reason text,
    concurrency_limit bigint,
    weight smallint DEFAULT 1 NOT NULL,
    outbound_proxy_url text,
    outbound_proxy_id text,
    notes text,
    model_access_json jsonb DEFAULT '{"mode": "all", "models": []}'::jsonb NOT NULL,
    reset_credit_automation_json jsonb,
    reset_credit_next_run_at timestamp with time zone,
    CONSTRAINT provider_accounts_authentication_kind_ck CHECK ((authentication_kind ~ '^[a-z][a-z0-9_]{0,63}$'::text)),
    CONSTRAINT provider_accounts_concurrency_limit_ck CHECK (((concurrency_limit IS NULL) OR ((concurrency_limit >= 1) AND (concurrency_limit <= '4294967295'::bigint)))),
    CONSTRAINT provider_accounts_credential_state_ck CHECK ((credential_state = ANY (ARRAY['unknown'::text, 'ready'::text, 'expired'::text, 'banned'::text, 'invalid'::text]))),
    CONSTRAINT provider_accounts_error_reason_ck CHECK (((last_error_reason IS NULL) OR (last_error_reason = ANY (ARRAY['account_unverified'::text, 'access_token_expired'::text, 'credential_expired'::text, 'credential_invalid'::text, 'account_banned'::text])))),
    CONSTRAINT provider_accounts_model_access_ck CHECK (((jsonb_typeof(model_access_json) = 'object'::text) AND (model_access_json ?& ARRAY['mode'::text, 'models'::text]) AND (((model_access_json - 'mode'::text) - 'models'::text) = '{}'::jsonb) AND (octet_length((model_access_json)::text) <= 131072) AND
CASE
    WHEN (jsonb_typeof((model_access_json -> 'models'::text)) = 'array'::text) THEN (
    CASE (model_access_json ->> 'mode'::text)
        WHEN 'all'::text THEN (jsonb_array_length((model_access_json -> 'models'::text)) = 0)
        WHEN 'allowlist'::text THEN ((jsonb_array_length((model_access_json -> 'models'::text)) >= 1) AND (jsonb_array_length((model_access_json -> 'models'::text)) <= 256))
        WHEN 'denylist'::text THEN ((jsonb_array_length((model_access_json -> 'models'::text)) >= 1) AND (jsonb_array_length((model_access_json -> 'models'::text)) <= 256))
        ELSE false
    END AND (NOT jsonb_path_exists(model_access_json, '$."models"[*]?(@.type() != "string")'::jsonpath)))
    ELSE false
END)),
    CONSTRAINT provider_accounts_notes_check CHECK (((notes IS NULL) OR (char_length(notes) <= 500))),
    CONSTRAINT provider_accounts_quota_access_state_ck CHECK ((quota_access_state = ANY (ARRAY['unknown'::text, 'allowed'::text, 'exhausted'::text]))),
    CONSTRAINT provider_accounts_quota_ck CHECK (((provider_quota_json IS NULL) OR ((jsonb_typeof(provider_quota_json) = 'object'::text) AND (octet_length((provider_quota_json)::text) <= 131072)))),
    CONSTRAINT provider_accounts_quota_evidence_ck CHECK (((quota_evidence IS NULL) OR (quota_evidence = ANY (ARRAY['provider_denied'::text, 'account_limit_reached'::text, 'usage_limit_reached'::text, 'payment_required'::text])))),
    CONSTRAINT provider_accounts_quota_fact_ck CHECK ((((quota_access_state = 'unknown'::text) AND (quota_evidence IS NULL) AND (quota_reset_at IS NULL)) OR ((quota_access_state = 'allowed'::text) AND (quota_evidence IS NULL) AND (quota_access_observed_at IS NOT NULL) AND (quota_reset_at IS NULL)) OR ((quota_access_state = 'exhausted'::text) AND (quota_evidence IS NOT NULL) AND (quota_access_observed_at IS NOT NULL)))),
    CONSTRAINT provider_accounts_quota_observation_ck CHECK (((provider_quota_json IS NULL) = (quota_observed_at IS NULL))),
    CONSTRAINT provider_accounts_refresh_ck CHECK ((has_refresh_token OR (next_refresh_at IS NULL))),
    CONSTRAINT provider_accounts_reset_credit_automation_shape CHECK ((((reset_credit_automation_json IS NULL) AND (reset_credit_next_run_at IS NULL)) OR COALESCE(((reset_credit_automation_json IS NOT NULL) AND (reset_credit_next_run_at IS NOT NULL) AND (jsonb_typeof(reset_credit_automation_json) = 'object'::text) AND (jsonb_typeof((reset_credit_automation_json -> 'enabled'::text)) = 'boolean'::text) AND (jsonb_typeof((reset_credit_automation_json -> 'revision'::text)) = 'number'::text) AND (jsonb_typeof((reset_credit_automation_json -> 'state'::text)) = 'object'::text)), false))),
    CONSTRAINT provider_accounts_revision_ck CHECK ((credential_revision > 0)),
    CONSTRAINT provider_accounts_time_ck CHECK (((created_at <= updated_at) AND (credential_observed_at <= updated_at) AND ((quota_access_observed_at IS NULL) OR (quota_access_observed_at <= updated_at)) AND ((quota_observed_at IS NULL) OR (quota_observed_at <= updated_at)))),
    CONSTRAINT provider_accounts_weight_ck CHECK (((weight >= 1) AND (weight <= 100))),
    CONSTRAINT provider_credentials_encrypted CHECK ((((jsonb_typeof(provider_credentials_json) = 'object'::text) AND ((provider_credentials_json ->> 'format'::text) = 'ovload.aes256gcm.v1'::text) AND (jsonb_typeof((provider_credentials_json -> 'nonce'::text)) = 'string'::text) AND (jsonb_typeof((provider_credentials_json -> 'ciphertext'::text)) = 'string'::text) AND (length((provider_credentials_json ->> 'nonce'::text)) = 24) AND ((length((provider_credentials_json ->> 'ciphertext'::text)) >= 32) AND (length((provider_credentials_json ->> 'ciphertext'::text)) <= 524320)) AND (octet_length((provider_credentials_json)::text) <= 524500)) IS TRUE))
);


--
-- Name: provider_authorization_receipts; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.provider_authorization_receipts (
    provider_kind text NOT NULL,
    flow_digest text NOT NULL,
    owner_digest text NOT NULL,
    config_revision bigint NOT NULL,
    accounts_json jsonb NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    expires_at timestamp with time zone DEFAULT (now() + '24:00:00'::interval) NOT NULL,
    CONSTRAINT provider_authorization_receipts_accounts_json_check CHECK (((jsonb_typeof(accounts_json) = 'array'::text) AND ((jsonb_array_length(accounts_json) >= 1) AND (jsonb_array_length(accounts_json) <= 200)) AND (octet_length((accounts_json)::text) <= 65536))),
    CONSTRAINT provider_authorization_receipts_check CHECK ((expires_at > created_at)),
    CONSTRAINT provider_authorization_receipts_config_revision_check CHECK ((config_revision > 0)),
    CONSTRAINT provider_authorization_receipts_flow_digest_check CHECK ((flow_digest ~ '^[0-9a-f]{64}$'::text)),
    CONSTRAINT provider_authorization_receipts_owner_digest_check CHECK ((owner_digest ~ '^[0-9a-f]{64}$'::text))
);


--
-- Name: referral_accounts; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.referral_accounts (
    user_id uuid NOT NULL,
    code text NOT NULL,
    CONSTRAINT referral_accounts_code_check CHECK ((code ~ '^[A-Z0-9_-]{4,32}$'::text))
);


--
-- Name: referral_invitations; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.referral_invitations (
    invitee_id uuid NOT NULL,
    inviter_id uuid NOT NULL,
    code text NOT NULL,
    created_at timestamp with time zone DEFAULT clock_timestamp() NOT NULL,
    CONSTRAINT referral_invitations_check CHECK ((invitee_id <> inviter_id))
);


--
-- Name: referral_rebates; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.referral_rebates (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    recharge_id uuid NOT NULL,
    inviter_id uuid NOT NULL,
    invitee_id uuid NOT NULL,
    amount_usd numeric(20,10) NOT NULL,
    rate numeric(5,2) NOT NULL,
    available_at timestamp with time zone NOT NULL,
    created_at timestamp with time zone DEFAULT clock_timestamp() NOT NULL,
    CONSTRAINT referral_rebates_amount_usd_check CHECK ((amount_usd > (0)::numeric)),
    CONSTRAINT referral_rebates_rate_check CHECK (((rate > (0)::numeric) AND (rate <= (100)::numeric)))
);


--
-- Name: referral_transfers; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.referral_transfers (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    user_id uuid NOT NULL,
    tenant_id uuid NOT NULL,
    idempotency_key text NOT NULL,
    amount_usd numeric(20,10) NOT NULL,
    wallet_balance_after_usd numeric(20,10) NOT NULL,
    frozen_usd numeric(20,10) NOT NULL,
    total_usd numeric(20,10) NOT NULL,
    created_at timestamp with time zone DEFAULT clock_timestamp() NOT NULL,
    CONSTRAINT referral_transfers_amount_usd_check CHECK ((amount_usd > (0)::numeric)),
    CONSTRAINT referral_transfers_idempotency_key_check CHECK (((length(idempotency_key) >= 1) AND (length(idempotency_key) <= 128)))
);


--
-- Name: request_analytics_15m; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.request_analytics_15m (
    bucket_start timestamp with time zone NOT NULL,
    collection text NOT NULL,
    dimensions text[] NOT NULL,
    outcome text NOT NULL,
    schema_version integer NOT NULL,
    histogram_version integer NOT NULL,
    counts jsonb NOT NULL,
    request_count bigint GENERATED ALWAYS AS (((counts ->> 'request_count'::text))::bigint) STORED,
    costs jsonb NOT NULL,
    distributions jsonb NOT NULL,
    last_used_at timestamp with time zone
);


--
-- Name: request_analytics_1d_counts; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.request_analytics_1d_counts (
    bucket_start timestamp with time zone NOT NULL,
    collection text NOT NULL,
    dimension text NOT NULL,
    outcome text NOT NULL,
    schema_version integer NOT NULL,
    histogram_version integer NOT NULL,
    request_count bigint NOT NULL,
    CONSTRAINT request_analytics_1d_counts_collection_check CHECK ((collection = ANY (ARRAY['account'::text, 'key'::text]))),
    CONSTRAINT request_analytics_1d_counts_request_count_check CHECK ((request_count >= 0))
);


--
-- Name: request_analytics_1h; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.request_analytics_1h (
    bucket_start timestamp with time zone NOT NULL,
    collection text NOT NULL,
    dimensions text[] NOT NULL,
    outcome text NOT NULL,
    schema_version integer NOT NULL,
    histogram_version integer NOT NULL,
    counts jsonb NOT NULL,
    request_count bigint GENERATED ALWAYS AS (((counts ->> 'request_count'::text))::bigint) STORED,
    costs jsonb NOT NULL,
    distributions jsonb NOT NULL,
    last_used_at timestamp with time zone
);


--
-- Name: request_analytics_build_state; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.request_analytics_build_state (
    singleton boolean DEFAULT true NOT NULL,
    schema_version integer DEFAULT 1 NOT NULL,
    histogram_version integer DEFAULT 1 NOT NULL,
    coverage_start timestamp with time zone,
    coverage_end timestamp with time zone,
    backfill_cursor_started_at timestamp with time zone,
    backfill_cursor_id text,
    backfill_complete boolean DEFAULT false NOT NULL,
    reset_phase smallint DEFAULT 0 NOT NULL,
    reset_cursor jsonb,
    generation bigint DEFAULT 0 NOT NULL,
    updated_at timestamp with time zone DEFAULT clock_timestamp() NOT NULL,
    CONSTRAINT request_analytics_build_state_check CHECK (((reset_phase <> 0) OR (reset_cursor IS NULL))),
    CONSTRAINT request_analytics_build_state_reset_phase_check CHECK (((reset_phase >= 0) AND (reset_phase <= 4))),
    CONSTRAINT request_analytics_build_state_singleton_check CHECK (singleton)
);


--
-- Name: request_analytics_change_version; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.request_analytics_change_version
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: request_analytics_facts; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.request_analytics_facts (
    id text NOT NULL,
    started_at timestamp with time zone,
    completed_at timestamp with time zone,
    client_api_key_ref text,
    provider_account_ref text,
    routing_group_refs text[],
    operation text,
    provider_kind text,
    requested_model_id text,
    upstream_model_id text,
    outcome text,
    client_status_code integer,
    upstream_status_code integer,
    client_transport text,
    upstream_transport text,
    attempt_count integer,
    client_response_id bytea,
    upstream_response_id bytea,
    upstream_request_id text,
    recovered_at timestamp with time zone,
    downstream_committed_at timestamp with time zone,
    request_kind text,
    image_generation_requested boolean,
    image_generation_succeeded boolean,
    error_kind text,
    input_tokens bigint,
    output_tokens bigint,
    cached_input_tokens bigint,
    cache_write_input_tokens bigint,
    reasoning_output_tokens bigint,
    image_input_tokens bigint,
    image_output_tokens bigint,
    total_tokens bigint,
    cost_source text,
    cost_currency text,
    cost_amount numeric(20,10),
    first_token_ms bigint,
    latency_ms bigint,
    admission_decision_ms bigint,
    account_selection_wait_ms bigint,
    upstream_response_ms bigint,
    capacity_used_slots bigint,
    capacity_total_slots bigint,
    standard_cost_amount numeric(20,10),
    no_cache_cost_amount numeric(20,10),
    source_version bigint NOT NULL,
    schema_version integer DEFAULT 1 NOT NULL,
    ops_failure_count bigint DEFAULT 0 NOT NULL,
    ops_rate_limited_count bigint DEFAULT 0 NOT NULL,
    ops_auth_failure_count bigint DEFAULT 0 NOT NULL,
    ops_provider_5xx_count bigint DEFAULT 0 NOT NULL
);


--
-- Name: request_analytics_pending_buckets; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.request_analytics_pending_buckets (
    bucket_start timestamp with time zone NOT NULL,
    change_version bigint DEFAULT nextval('public.request_analytics_change_version'::regclass) NOT NULL,
    oldest_pending_at timestamp with time zone NOT NULL,
    build_version bigint,
    build_phase smallint DEFAULT 0 NOT NULL,
    build_started_at timestamp with time zone,
    build_id text,
    build_collection text,
    build_dimensions text[],
    build_outcome text,
    CONSTRAINT request_analytics_pending_buckets_build_phase_check CHECK (((build_phase >= 0) AND (build_phase <= 4)))
);


--
-- Name: request_analytics_pending_requests; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.request_analytics_pending_requests (
    request_id text NOT NULL,
    change_version bigint DEFAULT nextval('public.request_analytics_change_version'::regclass) NOT NULL,
    oldest_pending_at timestamp with time zone DEFAULT clock_timestamp() NOT NULL
);


--
-- Name: retail_billing_commands; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.retail_billing_commands (
    operation_id text NOT NULL,
    tenant_id uuid NOT NULL,
    command text NOT NULL,
    idempotency_key text NOT NULL,
    fingerprint bytea NOT NULL,
    created_at timestamp with time zone DEFAULT clock_timestamp() NOT NULL,
    CONSTRAINT retail_billing_commands_command_check CHECK ((command = ANY (ARRAY['record_dispatch'::text, 'complete'::text]))),
    CONSTRAINT retail_billing_commands_fingerprint_check CHECK ((octet_length(fingerprint) = 32)),
    CONSTRAINT retail_billing_commands_idempotency_key_check CHECK (((octet_length(idempotency_key) >= 1) AND (octet_length(idempotency_key) <= 128) AND (idempotency_key ~ '^[!-~]+$'::text)))
);


--
-- Name: retail_price_book_revisions; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.retail_price_book_revisions (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    revision_no bigint NOT NULL,
    status text DEFAULT 'draft'::text NOT NULL,
    effective_at timestamp with time zone NOT NULL,
    created_by uuid NOT NULL,
    published_by uuid,
    checksum bytea,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    published_at timestamp with time zone,
    retired_at timestamp with time zone,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    row_version bigint DEFAULT 1 NOT NULL,
    CONSTRAINT retail_price_book_revision_checksum_ck CHECK (((checksum IS NULL) OR (octet_length(checksum) = 32))),
    CONSTRAINT retail_price_book_revision_number_ck CHECK ((revision_no > 0)),
    CONSTRAINT retail_price_book_revision_state_ck CHECK ((((status = 'draft'::text) AND (published_at IS NULL) AND (published_by IS NULL) AND (retired_at IS NULL)) OR ((status = 'published'::text) AND (published_at IS NOT NULL) AND (published_by IS NOT NULL) AND (checksum IS NOT NULL) AND (retired_at IS NULL)) OR ((status = 'retired'::text) AND (published_at IS NOT NULL) AND (published_by IS NOT NULL) AND (checksum IS NOT NULL) AND (retired_at IS NOT NULL)))),
    CONSTRAINT retail_price_book_revision_status_ck CHECK ((status = ANY (ARRAY['draft'::text, 'published'::text, 'retired'::text]))),
    CONSTRAINT retail_price_book_revision_time_ck CHECK ((created_at <= updated_at)),
    CONSTRAINT retail_price_revision_row_version_ck CHECK ((row_version > 0))
);


--
-- Name: retail_price_catalog; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.retail_price_catalog (
    singleton boolean DEFAULT true NOT NULL,
    generation bigint DEFAULT 1 NOT NULL,
    published_revision_id uuid,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT retail_price_catalog_generation_check CHECK ((generation > 0)),
    CONSTRAINT retail_price_catalog_singleton_check CHECK (singleton)
);


--
-- Name: retail_price_commands; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.retail_price_commands (
    actor_principal_id uuid NOT NULL,
    session_id uuid NOT NULL,
    command text NOT NULL,
    idempotency_key text NOT NULL,
    fingerprint bytea NOT NULL,
    revision_id uuid NOT NULL,
    catalog_generation bigint NOT NULL,
    reason text NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT retail_price_commands_catalog_generation_check CHECK ((catalog_generation > 0)),
    CONSTRAINT retail_price_commands_command_check CHECK ((command = ANY (ARRAY['create'::text, 'publish'::text, 'retire'::text]))),
    CONSTRAINT retail_price_commands_fingerprint_check CHECK ((octet_length(fingerprint) = 32)),
    CONSTRAINT retail_price_commands_idempotency_key_check CHECK (((octet_length(idempotency_key) >= 1) AND (octet_length(idempotency_key) <= 128) AND (idempotency_key ~ '^[!-~]+$'::text))),
    CONSTRAINT retail_price_commands_reason_check CHECK (((octet_length(reason) >= 1) AND (octet_length(reason) <= 512) AND (reason = btrim(reason)) AND (reason !~ '[[:cntrl:]]'::text)))
);


--
-- Name: retail_price_revision_no_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.retail_price_revision_no_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: retail_price_revision_no_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.retail_price_revision_no_seq OWNED BY public.retail_price_book_revisions.revision_no;


--
-- Name: retail_rate_cards; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.retail_rate_cards (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    revision_id uuid NOT NULL,
    account_group_id text,
    public_model_id text NOT NULL,
    service_tier text NOT NULL,
    time_band_id text NOT NULL,
    context_min_tokens bigint DEFAULT 0 NOT NULL,
    context_max_tokens bigint,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT retail_rate_cards_context_ck CHECK (((context_min_tokens >= 0) AND ((context_max_tokens IS NULL) OR (context_max_tokens > context_min_tokens)))),
    CONSTRAINT retail_rate_cards_model_ck CHECK (((octet_length(public_model_id) >= 1) AND (octet_length(public_model_id) <= 256) AND (public_model_id = btrim(public_model_id)) AND (public_model_id !~ '[[:cntrl:]]'::text))),
    CONSTRAINT retail_rate_cards_tier_ck CHECK (((octet_length(service_tier) >= 1) AND (octet_length(service_tier) <= 64) AND (service_tier = btrim(service_tier)) AND (service_tier !~ '[[:cntrl:]]'::text)))
);


--
-- Name: retail_rates; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.retail_rates (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    rate_card_id uuid NOT NULL,
    dimension text NOT NULL,
    unit text NOT NULL,
    billable boolean NOT NULL,
    rate_usd_per_unit numeric(20,10) NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT retail_rates_amount_ck CHECK (((rate_usd_per_unit >= (0)::numeric) AND ((billable AND (rate_usd_per_unit > (0)::numeric)) OR ((NOT billable) AND (rate_usd_per_unit = (0)::numeric))))),
    CONSTRAINT retail_rates_unit_ck CHECK ((((dimension = ANY (ARRAY['input_tokens'::text, 'cache_read_tokens'::text, 'cache_write_tokens_5m'::text, 'cache_write_tokens_1h'::text, 'output_tokens'::text, 'audio_input_tokens'::text, 'audio_output_tokens'::text])) AND (unit = 'per_1m_tokens'::text)) OR ((dimension = ANY (ARRAY['image_input'::text, 'image_output'::text])) AND (unit = 'per_image'::text)) OR ((dimension = ANY (ARRAY['audio_input_seconds'::text, 'audio_output_seconds'::text])) AND (unit = 'per_audio_second'::text)) OR ((dimension = ANY (ARRAY['search_calls'::text, 'tool_calls'::text])) AND (unit = 'per_call'::text)) OR ((dimension = 'request_fee'::text) AND (unit = 'per_request'::text))))
);


--
-- Name: retail_time_bands; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.retail_time_bands (
    revision_id uuid NOT NULL,
    id text NOT NULL,
    timezone text NOT NULL,
    weekdays smallint[] NOT NULL,
    local_start_minute smallint NOT NULL,
    local_end_minute smallint NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT retail_time_bands_id_ck CHECK (((octet_length(id) >= 1) AND (octet_length(id) <= 64) AND (id = btrim(id)) AND (id !~ '[[:cntrl:]]'::text))),
    CONSTRAINT retail_time_bands_minutes_ck CHECK (((local_start_minute >= 0) AND (local_start_minute <= 1439) AND ((local_end_minute >= 1) AND (local_end_minute <= 1440)) AND (local_start_minute < local_end_minute))),
    CONSTRAINT retail_time_bands_timezone_ck CHECK (((octet_length(timezone) >= 1) AND (octet_length(timezone) <= 128) AND (timezone = btrim(timezone)))),
    CONSTRAINT retail_time_bands_weekdays_ck CHECK (((cardinality(weekdays) >= 1) AND (cardinality(weekdays) <= 7) AND (array_position(weekdays, NULL::smallint) IS NULL) AND (weekdays <@ ARRAY[(1)::smallint, (2)::smallint, (3)::smallint, (4)::smallint, (5)::smallint, (6)::smallint, (7)::smallint])))
);


--
-- Name: runtime_settings; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.runtime_settings (
    id bigint NOT NULL,
    config_revision bigint DEFAULT 1 NOT NULL,
    admin_api_key text,
    refresh_margin_seconds bigint DEFAULT 300 NOT NULL,
    refresh_concurrency bigint DEFAULT 0 NOT NULL,
    max_concurrent_per_account bigint DEFAULT 5 NOT NULL,
    rotation_strategy text DEFAULT 'smart'::text NOT NULL,
    model_mappings_json jsonb DEFAULT '{}'::jsonb NOT NULL,
    usage_retention_days bigint DEFAULT 31 NOT NULL,
    ops_event_retention_days bigint DEFAULT 30 NOT NULL,
    audit_retention_days bigint DEFAULT 90 NOT NULL,
    updated_at timestamp with time zone NOT NULL,
    min_codex_desktop_version text,
    min_codex_cli_version text,
    max_waiting_per_key bigint DEFAULT 0 NOT NULL,
    max_waiting_per_account bigint DEFAULT 0 NOT NULL,
    concurrency_wait_timeout_seconds bigint DEFAULT 30 NOT NULL,
    account_auto_freeze_enabled boolean DEFAULT false NOT NULL,
    account_auto_freeze_threshold bigint DEFAULT 12 NOT NULL,
    account_auto_freeze_window_seconds bigint DEFAULT 600 NOT NULL,
    account_auto_freeze_duration_seconds bigint DEFAULT 7200 NOT NULL,
    account_auto_freeze_probe_enabled boolean DEFAULT true NOT NULL,
    account_auto_freeze_probe_model text,
    account_auto_freeze_adaptive_concurrency boolean DEFAULT true NOT NULL,
    request_location_enabled boolean DEFAULT false NOT NULL,
    request_location_json jsonb DEFAULT '{"city": "Piketon", "region": "Ohio", "country": "US", "timezone": "America/New_York"}'::jsonb NOT NULL,
    responses_max_decompressed_body_bytes bigint DEFAULT 67108864 NOT NULL,
    provider_request_profiles_json jsonb DEFAULT '{}'::jsonb NOT NULL,
    pricing_overrides_json jsonb DEFAULT '{}'::jsonb NOT NULL,
    pricing_synced_json jsonb DEFAULT '{}'::jsonb NOT NULL,
    pricing_synced_at timestamp with time zone,
    account_warmup_enabled boolean DEFAULT false NOT NULL,
    account_warmup_schedule_time text DEFAULT '08:00'::text NOT NULL,
    account_warmup_model text,
    smart_scheduling_json jsonb DEFAULT '{"loadWeight": 1.0, "queueWeight": 0.0, "quotaWeight": 0.8, "resetWeight": 0.0, "healthWeight": 1.0, "latencyWeight": 0.5}'::jsonb NOT NULL,
    account_warmup_cursor timestamp with time zone,
    openai_guardian_reserved_concurrency bigint DEFAULT 0 NOT NULL,
    openai_account_affinity text DEFAULT 'strict'::text NOT NULL,
    max_account_rotations bigint DEFAULT 3 NOT NULL,
    openai_session_affinity_ttl_hours bigint DEFAULT 24 NOT NULL,
    codex_privacy_policy_json jsonb DEFAULT '{"rules": [], "enabled": false, "onError": "skip_rule"}'::jsonb NOT NULL,
    reset_credit_lead_minutes integer DEFAULT 10 NOT NULL,
    reset_credit_max_weekly_remaining_percent integer,
    CONSTRAINT account_warmup_requires_model CHECK (((NOT account_warmup_enabled) OR (account_warmup_model IS NOT NULL))),
    CONSTRAINT runtime_settings_account_auto_freeze_duration_seconds_check CHECK (((account_auto_freeze_duration_seconds >= 300) AND (account_auto_freeze_duration_seconds <= 604800))),
    CONSTRAINT runtime_settings_account_auto_freeze_probe_model_check CHECK (((account_auto_freeze_probe_model IS NULL) OR ((octet_length(account_auto_freeze_probe_model) >= 1) AND (octet_length(account_auto_freeze_probe_model) <= 128) AND (account_auto_freeze_probe_model = btrim(account_auto_freeze_probe_model)) AND (account_auto_freeze_probe_model !~ '[[:cntrl:]]'::text)))),
    CONSTRAINT runtime_settings_account_auto_freeze_threshold_check CHECK (((account_auto_freeze_threshold >= 2) AND (account_auto_freeze_threshold <= 1000))),
    CONSTRAINT runtime_settings_account_auto_freeze_window_seconds_check CHECK (((account_auto_freeze_window_seconds >= 60) AND (account_auto_freeze_window_seconds <= 3600))),
    CONSTRAINT runtime_settings_account_warmup_model_check CHECK (((account_warmup_model IS NULL) OR ((octet_length(account_warmup_model) >= 1) AND (octet_length(account_warmup_model) <= 128) AND (account_warmup_model = btrim(account_warmup_model)) AND (account_warmup_model !~ '[[:cntrl:]]'::text)))),
    CONSTRAINT runtime_settings_account_warmup_schedule_time_check CHECK (((octet_length(account_warmup_schedule_time) >= 5) AND (octet_length(account_warmup_schedule_time) <= 255) AND (account_warmup_schedule_time = btrim(account_warmup_schedule_time)) AND (account_warmup_schedule_time !~ '[[:cntrl:]]'::text) AND (account_warmup_schedule_time ~ '^([01][0-9]|2[0-3]):[0-5][0-9](,([01][0-9]|2[0-3]):[0-5][0-9])*$'::text))),
    CONSTRAINT runtime_settings_client_versions_ck CHECK ((((min_codex_desktop_version IS NULL) OR ((octet_length(min_codex_desktop_version) >= 1) AND (octet_length(min_codex_desktop_version) <= 64) AND (min_codex_desktop_version = btrim(min_codex_desktop_version)) AND (min_codex_desktop_version !~ '[[:cntrl:]]'::text))) AND ((min_codex_cli_version IS NULL) OR ((octet_length(min_codex_cli_version) >= 1) AND (octet_length(min_codex_cli_version) <= 64) AND (min_codex_cli_version = btrim(min_codex_cli_version)) AND (min_codex_cli_version !~ '[[:cntrl:]]'::text))))),
    CONSTRAINT runtime_settings_codex_privacy_policy_json_check CHECK (((jsonb_typeof(codex_privacy_policy_json) = 'object'::text) AND (jsonb_typeof((codex_privacy_policy_json -> 'enabled'::text)) = 'boolean'::text) AND ((codex_privacy_policy_json ->> 'onError'::text) = ANY (ARRAY['skip_rule'::text, 'reject_request'::text])) AND (jsonb_typeof((codex_privacy_policy_json -> 'rules'::text)) = 'array'::text) AND (codex_privacy_policy_json ?& ARRAY['enabled'::text, 'onError'::text, 'rules'::text]))),
    CONSTRAINT runtime_settings_concurrency_wait_timeout_seconds_check CHECK (((concurrency_wait_timeout_seconds >= 1) AND (concurrency_wait_timeout_seconds <= 120))),
    CONSTRAINT runtime_settings_max_account_rotations_check CHECK (((max_account_rotations >= 0) AND (max_account_rotations <= 31))),
    CONSTRAINT runtime_settings_max_waiting_per_account_check CHECK (((max_waiting_per_account >= 0) AND (max_waiting_per_account <= 1000))),
    CONSTRAINT runtime_settings_max_waiting_per_key_check CHECK (((max_waiting_per_key >= 0) AND (max_waiting_per_key <= 1000))),
    CONSTRAINT runtime_settings_model_mappings_ck CHECK (((jsonb_typeof(model_mappings_json) = 'object'::text) AND (octet_length((model_mappings_json)::text) <= 131072))),
    CONSTRAINT runtime_settings_openai_account_affinity_check CHECK ((openai_account_affinity = ANY (ARRAY['relaxed'::text, 'preferred'::text, 'strict'::text]))),
    CONSTRAINT runtime_settings_openai_guardian_reserved_concurrency_check CHECK (((openai_guardian_reserved_concurrency >= 0) AND (openai_guardian_reserved_concurrency <= '4294967295'::bigint))),
    CONSTRAINT runtime_settings_openai_session_affinity_ttl_hours_check CHECK (((openai_session_affinity_ttl_hours >= 1) AND (openai_session_affinity_ttl_hours <= 720))),
    CONSTRAINT runtime_settings_pricing_overrides_json_check CHECK ((jsonb_typeof(pricing_overrides_json) = 'object'::text)),
    CONSTRAINT runtime_settings_pricing_synced_json_check CHECK ((jsonb_typeof(pricing_synced_json) = 'object'::text)),
    CONSTRAINT runtime_settings_refresh_ck CHECK (((refresh_margin_seconds > 0) AND (refresh_concurrency >= 0) AND (max_concurrent_per_account >= 0))),
    CONSTRAINT runtime_settings_request_location_valid CHECK (((jsonb_typeof(request_location_json) = 'object'::text) AND (request_location_json ?& ARRAY['country'::text, 'region'::text, 'city'::text, 'timezone'::text]) AND ((request_location_json - ARRAY['country'::text, 'region'::text, 'city'::text, 'timezone'::text]) = '{}'::jsonb) AND (jsonb_typeof((request_location_json -> 'country'::text)) = 'string'::text) AND ((request_location_json ->> 'country'::text) ~ '^[A-Z]{2}$'::text) AND (jsonb_typeof((request_location_json -> 'region'::text)) = 'string'::text) AND ((char_length(btrim((request_location_json ->> 'region'::text))) >= 1) AND (char_length(btrim((request_location_json ->> 'region'::text))) <= 128)) AND (jsonb_typeof((request_location_json -> 'city'::text)) = 'string'::text) AND ((char_length(btrim((request_location_json ->> 'city'::text))) >= 1) AND (char_length(btrim((request_location_json ->> 'city'::text))) <= 128)) AND (jsonb_typeof((request_location_json -> 'timezone'::text)) = 'string'::text) AND (char_length((request_location_json ->> 'timezone'::text)) > 0))),
    CONSTRAINT runtime_settings_request_profiles_object CHECK ((jsonb_typeof(provider_request_profiles_json) = 'object'::text)),
    CONSTRAINT runtime_settings_reset_credit_lead_minutes_check CHECK (((reset_credit_lead_minutes >= 1) AND (reset_credit_lead_minutes <= 1440))),
    CONSTRAINT runtime_settings_reset_credit_max_weekly_remaining_percen_check CHECK (((reset_credit_max_weekly_remaining_percent >= 0) AND (reset_credit_max_weekly_remaining_percent <= 100))),
    CONSTRAINT runtime_settings_responses_max_decompressed_body_bytes_check CHECK ((responses_max_decompressed_body_bytes > 0)),
    CONSTRAINT runtime_settings_retention_ck CHECK (((usage_retention_days >= 1) AND (usage_retention_days <= 365) AND (ops_event_retention_days > 0) AND (audit_retention_days > 0))),
    CONSTRAINT runtime_settings_revision_ck CHECK ((config_revision > 0)),
    CONSTRAINT runtime_settings_rotation_ck CHECK ((rotation_strategy = ANY (ARRAY['smart'::text, 'quota_reset_priority'::text, 'round_robin'::text, 'sticky'::text]))),
    CONSTRAINT runtime_settings_singleton_ck CHECK ((id = 1)),
    CONSTRAINT runtime_settings_smart_scheduling_json_check CHECK ((jsonb_typeof(smart_scheduling_json) = 'object'::text))
);


--
-- Name: site_settings; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.site_settings (
    singleton boolean DEFAULT true NOT NULL,
    revision bigint DEFAULT 1 NOT NULL,
    name text DEFAULT 'Ovload Gateway'::text NOT NULL,
    subtitle text DEFAULT ''::text NOT NULL,
    support text DEFAULT ''::text NOT NULL,
    endpoint text DEFAULT ''::text NOT NULL,
    logo_png bytea,
    logo_width integer,
    logo_height integer,
    updated_at timestamp with time zone DEFAULT clock_timestamp() NOT NULL,
    CONSTRAINT site_settings_endpoint_ck CHECK (((char_length(endpoint) <= 500) AND (endpoint !~ '[[:cntrl:][:space:]]'::text))),
    CONSTRAINT site_settings_logo_ck CHECK ((((logo_png IS NULL) AND (logo_width IS NULL) AND (logo_height IS NULL)) OR ((logo_png IS NOT NULL) AND (logo_width IS NOT NULL) AND (logo_height IS NOT NULL) AND ((octet_length(logo_png) >= 1) AND (octet_length(logo_png) <= 307200)) AND ((logo_width >= 1) AND (logo_width <= 256)) AND ((logo_height >= 1) AND (logo_height <= 256))))),
    CONSTRAINT site_settings_name_ck CHECK (((char_length(name) >= 1) AND (char_length(name) <= 80) AND (name = btrim(name)) AND (name !~ '[[:cntrl:]]'::text))),
    CONSTRAINT site_settings_revision_check CHECK ((revision > 0)),
    CONSTRAINT site_settings_singleton_check CHECK (singleton),
    CONSTRAINT site_settings_subtitle_ck CHECK (((char_length(subtitle) <= 160) AND (subtitle !~ '[[:cntrl:]]'::text))),
    CONSTRAINT site_settings_support_ck CHECK (((char_length(support) <= 500) AND (support !~ '[[:cntrl:]]'::text)))
);


--
-- Name: system_log_changes; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.system_log_changes (
    id bigint NOT NULL,
    occurred_at timestamp with time zone DEFAULT clock_timestamp() NOT NULL,
    principal_id uuid NOT NULL,
    action text NOT NULL,
    details jsonb NOT NULL
);


--
-- Name: system_log_changes_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.system_log_changes_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: system_log_changes_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.system_log_changes_id_seq OWNED BY public.system_log_changes.id;


--
-- Name: system_log_config; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.system_log_config (
    singleton boolean DEFAULT true NOT NULL,
    revision bigint DEFAULT 1 NOT NULL,
    enabled boolean DEFAULT true NOT NULL,
    level text DEFAULT 'INFO'::text NOT NULL,
    retention_days integer DEFAULT 7 NOT NULL,
    CONSTRAINT system_log_config_level_check CHECK ((level = ANY (ARRAY['DEBUG'::text, 'INFO'::text, 'WARN'::text, 'ERROR'::text]))),
    CONSTRAINT system_log_config_retention_days_check CHECK (((retention_days >= 1) AND (retention_days <= 90))),
    CONSTRAINT system_log_config_revision_check CHECK ((revision > 0)),
    CONSTRAINT system_log_config_singleton_check CHECK (singleton)
);


--
-- Name: system_logs; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.system_logs (
    id text NOT NULL,
    occurred_at timestamp with time zone NOT NULL,
    level text NOT NULL,
    component text NOT NULL,
    message text NOT NULL,
    request_id text,
    provider text,
    account_id text,
    fields jsonb DEFAULT '{}'::jsonb NOT NULL
);


--
-- Name: wallet_credit_commands; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.wallet_credit_commands (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    actor_principal_id uuid NOT NULL,
    session_id uuid NOT NULL,
    idempotency_key text NOT NULL,
    fingerprint bytea NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    paid_cny numeric(20,2),
    CONSTRAINT wallet_credit_commands_fingerprint_ck CHECK ((octet_length(fingerprint) = 32)),
    CONSTRAINT wallet_credit_commands_key_ck CHECK (((octet_length(idempotency_key) >= 1) AND (octet_length(idempotency_key) <= 128) AND (idempotency_key = btrim(idempotency_key)))),
    CONSTRAINT wallet_credit_commands_paid_cny_check CHECK ((paid_cny > (0)::numeric))
);


--
-- Name: wallet_credit_grants; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.wallet_credit_grants (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    command_id uuid NOT NULL,
    ledger_entry_id uuid NOT NULL,
    amount_usd numeric(20,10) NOT NULL,
    balance_after_usd numeric(20,10) NOT NULL,
    held_after_usd numeric(20,10) NOT NULL,
    reason text NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT wallet_credit_grants_amount_ck CHECK (((amount_usd > (0)::numeric) AND (balance_after_usd >= (0)::numeric) AND (held_after_usd >= (0)::numeric) AND (held_after_usd <= balance_after_usd))),
    CONSTRAINT wallet_credit_grants_reason_ck CHECK (((octet_length(reason) >= 1) AND (octet_length(reason) <= 512) AND (reason = btrim(reason)) AND (reason !~ '[[:cntrl:]]'::text)))
);


--
-- Name: wallet_ledger_entries; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.wallet_ledger_entries (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    direction text NOT NULL,
    entry_kind text NOT NULL,
    amount_usd numeric(20,10) NOT NULL,
    source_id uuid,
    operation_id text,
    related_entry_id uuid,
    idempotency_key text NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT wallet_ledger_entries_amount_ck CHECK ((amount_usd > (0)::numeric)),
    CONSTRAINT wallet_ledger_entries_direction_ck CHECK ((direction = ANY (ARRAY['credit'::text, 'debit'::text]))),
    CONSTRAINT wallet_ledger_entries_idempotency_ck CHECK (((octet_length(idempotency_key) >= 1) AND (octet_length(idempotency_key) <= 128) AND (idempotency_key = btrim(idempotency_key)))),
    CONSTRAINT wallet_ledger_entries_kind_ck CHECK ((((entry_kind = ANY (ARRAY['operator_credit'::text, 'registration_gift'::text, 'referral_transfer'::text, 'lottery_reward'::text, 'payment_credit'::text, 'redemption_credit'::text])) AND (direction = 'credit'::text) AND (source_id IS NOT NULL) AND (operation_id IS NULL) AND (related_entry_id IS NULL)) OR ((entry_kind = ANY (ARRAY['subscription_purchase'::text, 'execution_usage'::text])) AND (direction = 'debit'::text) AND (source_id IS NOT NULL) AND (operation_id IS NULL) AND (related_entry_id IS NULL)) OR ((entry_kind = 'customer_usage'::text) AND (direction = 'debit'::text) AND (source_id IS NULL) AND (operation_id IS NOT NULL) AND (related_entry_id IS NULL)) OR ((entry_kind = 'migration_opening'::text) AND (direction = 'credit'::text) AND (source_id = tenant_id) AND (operation_id IS NULL) AND (related_entry_id IS NULL)) OR ((entry_kind = 'correction_credit'::text) AND (direction = 'credit'::text) AND (related_entry_id IS NOT NULL) AND (operation_id IS NULL)) OR ((entry_kind = 'correction_debit'::text) AND (direction = 'debit'::text) AND (related_entry_id IS NOT NULL) AND (operation_id IS NULL))))
);


--
-- Name: workspace_settings; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.workspace_settings (
    kind text NOT NULL,
    revision bigint DEFAULT 1 NOT NULL,
    "values" jsonb NOT NULL,
    updated_at timestamp with time zone DEFAULT clock_timestamp() NOT NULL,
    CONSTRAINT workspace_settings_kind_check CHECK ((kind = ANY (ARRAY['features'::text, 'pages'::text]))),
    CONSTRAINT workspace_settings_revision_check CHECK ((revision > 0)),
    CONSTRAINT workspace_settings_values_check CHECK ((jsonb_typeof("values") = 'object'::text))
);


--
-- Name: commerce_subscriptions display_id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.commerce_subscriptions ALTER COLUMN display_id SET DEFAULT nextval('public.commerce_subscriptions_display_id_seq'::regclass);


--
-- Name: identity_users display_id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_users ALTER COLUMN display_id SET DEFAULT nextval('public.identity_users_display_id_seq'::regclass);


--
-- Name: lottery_rounds id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.lottery_rounds ALTER COLUMN id SET DEFAULT nextval('public.lottery_rounds_id_seq'::regclass);


--
-- Name: retail_price_book_revisions revision_no; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.retail_price_book_revisions ALTER COLUMN revision_no SET DEFAULT nextval('public.retail_price_revision_no_seq'::regclass);


--
-- Name: system_log_changes id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.system_log_changes ALTER COLUMN id SET DEFAULT nextval('public.system_log_changes_id_seq'::regclass);


--
-- Name: account_group_accounts account_group_accounts_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.account_group_accounts
    ADD CONSTRAINT account_group_accounts_pkey PRIMARY KEY (account_group_id, provider_account_id);


--
-- Name: account_group_usage_totals account_group_usage_totals_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.account_group_usage_totals
    ADD CONSTRAINT account_group_usage_totals_pkey PRIMARY KEY (group_id, minute);


--
-- Name: account_groups account_groups_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.account_groups
    ADD CONSTRAINT account_groups_pkey PRIMARY KEY (id);


--
-- Name: admin_audit_events admin_audit_events_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.admin_audit_events
    ADD CONSTRAINT admin_audit_events_pkey PRIMARY KEY (id);


--
-- Name: admin_users admin_users_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.admin_users
    ADD CONSTRAINT admin_users_pkey PRIMARY KEY (id);


--
-- Name: announcement_reads announcement_reads_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.announcement_reads
    ADD CONSTRAINT announcement_reads_pkey PRIMARY KEY (announcement_id, user_id);


--
-- Name: announcements announcements_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.announcements
    ADD CONSTRAINT announcements_pkey PRIMARY KEY (id);


--
-- Name: application_settings application_settings_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.application_settings
    ADD CONSTRAINT application_settings_pkey PRIMARY KEY (kind);


--
-- Name: authentication_failures authentication_failures_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.authentication_failures
    ADD CONSTRAINT authentication_failures_pkey PRIMARY KEY (source_digest);


--
-- Name: authentication_security authentication_security_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.authentication_security
    ADD CONSTRAINT authentication_security_pkey PRIMARY KEY (singleton);


--
-- Name: backup_records backup_records_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.backup_records
    ADD CONSTRAINT backup_records_pkey PRIMARY KEY (id);


--
-- Name: backup_settings backup_settings_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.backup_settings
    ADD CONSTRAINT backup_settings_pkey PRIMARY KEY (id);


--
-- Name: billing_dispatch_evidence billing_dispatch_evidence_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.billing_dispatch_evidence
    ADD CONSTRAINT billing_dispatch_evidence_pkey PRIMARY KEY (operation_id, attempt_number, evidence_sequence);


--
-- Name: billing_dispatch_intents billing_dispatch_intents_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.billing_dispatch_intents
    ADD CONSTRAINT billing_dispatch_intents_pkey PRIMARY KEY (operation_id, attempt_number);


--
-- Name: billing_reconciliation_cases billing_reconciliation_cases_operation_id_key; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.billing_reconciliation_cases
    ADD CONSTRAINT billing_reconciliation_cases_operation_id_key UNIQUE (operation_id);


--
-- Name: billing_reconciliation_cases billing_reconciliation_cases_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.billing_reconciliation_cases
    ADD CONSTRAINT billing_reconciliation_cases_pkey PRIMARY KEY (id);


--
-- Name: billing_reconciliation_events billing_reconciliation_events_idempotency_uq; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.billing_reconciliation_events
    ADD CONSTRAINT billing_reconciliation_events_idempotency_uq UNIQUE (case_id, idempotency_key);


--
-- Name: billing_reconciliation_events billing_reconciliation_events_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.billing_reconciliation_events
    ADD CONSTRAINT billing_reconciliation_events_pkey PRIMARY KEY (id);


--
-- Name: billing_reservation_events billing_reservation_events_idempotency_uq; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.billing_reservation_events
    ADD CONSTRAINT billing_reservation_events_idempotency_uq UNIQUE (operation_id, idempotency_key);


--
-- Name: billing_reservation_events billing_reservation_events_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.billing_reservation_events
    ADD CONSTRAINT billing_reservation_events_pkey PRIMARY KEY (id);


--
-- Name: billing_reservations billing_reservations_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.billing_reservations
    ADD CONSTRAINT billing_reservations_pkey PRIMARY KEY (operation_id);


--
-- Name: billing_usage_components billing_usage_components_operation_dimension_uq; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.billing_usage_components
    ADD CONSTRAINT billing_usage_components_operation_dimension_uq UNIQUE (operation_id, dimension, unit);


--
-- Name: billing_usage_components billing_usage_components_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.billing_usage_components
    ADD CONSTRAINT billing_usage_components_pkey PRIMARY KEY (id);


--
-- Name: billing_usage_evidence billing_usage_evidence_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.billing_usage_evidence
    ADD CONSTRAINT billing_usage_evidence_pkey PRIMARY KEY (operation_id, evidence_sequence);


--
-- Name: billing_usage_evidence billing_usage_evidence_tenant_sequence_uq; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.billing_usage_evidence
    ADD CONSTRAINT billing_usage_evidence_tenant_sequence_uq UNIQUE (operation_id, tenant_id, evidence_sequence);


--
-- Name: billing_usage_receipts billing_usage_receipts_operation_tenant_uq; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.billing_usage_receipts
    ADD CONSTRAINT billing_usage_receipts_operation_tenant_uq UNIQUE (operation_id, tenant_id);


--
-- Name: billing_usage_receipts billing_usage_receipts_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.billing_usage_receipts
    ADD CONSTRAINT billing_usage_receipts_pkey PRIMARY KEY (operation_id);


--
-- Name: client_api_key_budget_windows client_api_key_budget_windows_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.client_api_key_budget_windows
    ADD CONSTRAINT client_api_key_budget_windows_pkey PRIMARY KEY (client_api_key_id);


--
-- Name: client_api_key_charge_events client_api_key_charge_events_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.client_api_key_charge_events
    ADD CONSTRAINT client_api_key_charge_events_pkey PRIMARY KEY (request_id);


--
-- Name: client_api_keys client_api_keys_billing_owner_uq; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.client_api_keys
    ADD CONSTRAINT client_api_keys_billing_owner_uq UNIQUE (id, tenant_id, user_id, wallet_tenant_id, account_group_id);


--
-- Name: client_api_keys client_api_keys_digest_uq; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.client_api_keys
    ADD CONSTRAINT client_api_keys_digest_uq UNIQUE (key_digest);


--
-- Name: client_api_keys client_api_keys_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.client_api_keys
    ADD CONSTRAINT client_api_keys_pkey PRIMARY KEY (id);


--
-- Name: commerce_codes commerce_codes_code_key; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.commerce_codes
    ADD CONSTRAINT commerce_codes_code_key UNIQUE (code);


--
-- Name: commerce_codes commerce_codes_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.commerce_codes
    ADD CONSTRAINT commerce_codes_pkey PRIMARY KEY (id);


--
-- Name: commerce_commands commerce_commands_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.commerce_commands
    ADD CONSTRAINT commerce_commands_pkey PRIMARY KEY (actor_id, idempotency_key);


--
-- Name: commerce_execution_charges commerce_execution_charges_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.commerce_execution_charges
    ADD CONSTRAINT commerce_execution_charges_pkey PRIMARY KEY (id);


--
-- Name: commerce_execution_charges commerce_execution_charges_request_id_key; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.commerce_execution_charges
    ADD CONSTRAINT commerce_execution_charges_request_id_key UNIQUE (request_id);


--
-- Name: commerce_plans commerce_plans_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.commerce_plans
    ADD CONSTRAINT commerce_plans_pkey PRIMARY KEY (id);


--
-- Name: commerce_purchases commerce_purchases_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.commerce_purchases
    ADD CONSTRAINT commerce_purchases_pkey PRIMARY KEY (id);


--
-- Name: commerce_purchases commerce_purchases_subscription_id_key; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.commerce_purchases
    ADD CONSTRAINT commerce_purchases_subscription_id_key UNIQUE (subscription_id);


--
-- Name: commerce_redemptions commerce_redemptions_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.commerce_redemptions
    ADD CONSTRAINT commerce_redemptions_pkey PRIMARY KEY (id);


--
-- Name: commerce_subscription_charges commerce_subscription_charges_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.commerce_subscription_charges
    ADD CONSTRAINT commerce_subscription_charges_pkey PRIMARY KEY (operation_id);


--
-- Name: commerce_subscriptions commerce_subscriptions_display_id_key; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.commerce_subscriptions
    ADD CONSTRAINT commerce_subscriptions_display_id_key UNIQUE (display_id);


--
-- Name: commerce_subscriptions commerce_subscriptions_id_tenant_id_user_id_key; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.commerce_subscriptions
    ADD CONSTRAINT commerce_subscriptions_id_tenant_id_user_id_key UNIQUE (id, tenant_id, user_id);


--
-- Name: commerce_subscriptions commerce_subscriptions_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.commerce_subscriptions
    ADD CONSTRAINT commerce_subscriptions_pkey PRIMARY KEY (id);


--
-- Name: confirmed_recharges confirmed_recharges_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.confirmed_recharges
    ADD CONSTRAINT confirmed_recharges_pkey PRIMARY KEY (id);


--
-- Name: content_audit_notifications content_audit_notifications_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.content_audit_notifications
    ADD CONSTRAINT content_audit_notifications_pkey PRIMARY KEY (id);


--
-- Name: content_audit_notifications content_audit_notifications_record_id_key; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.content_audit_notifications
    ADD CONSTRAINT content_audit_notifications_record_id_key UNIQUE (record_id);


--
-- Name: content_audit_records content_audit_records_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.content_audit_records
    ADD CONSTRAINT content_audit_records_pkey PRIMARY KEY (id);


--
-- Name: content_audit_records content_audit_records_request_id_stage_key; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.content_audit_records
    ADD CONSTRAINT content_audit_records_request_id_stage_key UNIQUE (request_id, stage);


--
-- Name: content_audit_violations content_audit_violations_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.content_audit_violations
    ADD CONSTRAINT content_audit_violations_pkey PRIMARY KEY (request_id, stage);


--
-- Name: gemini_account_metadata gemini_account_metadata_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.gemini_account_metadata
    ADD CONSTRAINT gemini_account_metadata_pkey PRIMARY KEY (account_id);


--
-- Name: generated_image_jobs generated_image_jobs_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.generated_image_jobs
    ADD CONSTRAINT generated_image_jobs_pkey PRIMARY KEY (id);


--
-- Name: generated_image_storage generated_image_storage_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.generated_image_storage
    ADD CONSTRAINT generated_image_storage_pkey PRIMARY KEY (singleton);


--
-- Name: identity_agreement_acceptances identity_agreement_acceptances_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_agreement_acceptances
    ADD CONSTRAINT identity_agreement_acceptances_pkey PRIMARY KEY (id);


--
-- Name: identity_agreement_versions identity_agreement_versions_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_agreement_versions
    ADD CONSTRAINT identity_agreement_versions_pkey PRIMARY KEY (revision);


--
-- Name: identity_audit_events identity_audit_events_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_audit_events
    ADD CONSTRAINT identity_audit_events_pkey PRIMARY KEY (id);


--
-- Name: identity_auth_budgets identity_auth_budgets_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_auth_budgets
    ADD CONSTRAINT identity_auth_budgets_pkey PRIMARY KEY (scope, bucket_digest);


--
-- Name: identity_external_identities identity_external_identities_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_external_identities
    ADD CONSTRAINT identity_external_identities_pkey PRIMARY KEY (provider, subject);


--
-- Name: identity_external_identities identity_external_identities_provider_user_id_key; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_external_identities
    ADD CONSTRAINT identity_external_identities_provider_user_id_key UNIQUE (provider, user_id);


--
-- Name: identity_grant_requests identity_grant_requests_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_grant_requests
    ADD CONSTRAINT identity_grant_requests_pkey PRIMARY KEY (id);


--
-- Name: identity_grants identity_grants_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_grants
    ADD CONSTRAINT identity_grants_pkey PRIMARY KEY (id);


--
-- Name: identity_lifecycle_challenges identity_lifecycle_challenges_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_lifecycle_challenges
    ADD CONSTRAINT identity_lifecycle_challenges_pkey PRIMARY KEY (id);


--
-- Name: identity_lifecycle_challenges identity_lifecycle_challenges_token_digest_key; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_lifecycle_challenges
    ADD CONSTRAINT identity_lifecycle_challenges_token_digest_key UNIQUE (token_digest);


--
-- Name: identity_management_principals identity_management_principals_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_management_principals
    ADD CONSTRAINT identity_management_principals_pkey PRIMARY KEY (id);


--
-- Name: identity_management_principals identity_management_principals_username_key; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_management_principals
    ADD CONSTRAINT identity_management_principals_username_key UNIQUE (username);


--
-- Name: identity_notification_outbox identity_notification_outbox_challenge_id_key; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_notification_outbox
    ADD CONSTRAINT identity_notification_outbox_challenge_id_key UNIQUE (challenge_id);


--
-- Name: identity_notification_outbox identity_notification_outbox_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_notification_outbox
    ADD CONSTRAINT identity_notification_outbox_pkey PRIMARY KEY (id);


--
-- Name: identity_oauth_attempts identity_oauth_attempts_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_oauth_attempts
    ADD CONSTRAINT identity_oauth_attempts_pkey PRIMARY KEY (state_digest);


--
-- Name: identity_profile_avatars identity_profile_avatars_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_profile_avatars
    ADD CONSTRAINT identity_profile_avatars_pkey PRIMARY KEY (owner_id);


--
-- Name: identity_registration_policy identity_registration_policy_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_registration_policy
    ADD CONSTRAINT identity_registration_policy_pkey PRIMARY KEY (singleton);


--
-- Name: identity_roles identity_roles_name_key; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_roles
    ADD CONSTRAINT identity_roles_name_key UNIQUE (name);


--
-- Name: identity_roles identity_roles_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_roles
    ADD CONSTRAINT identity_roles_pkey PRIMARY KEY (id);


--
-- Name: identity_security_mutex identity_security_mutex_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_security_mutex
    ADD CONSTRAINT identity_security_mutex_pkey PRIMARY KEY (id);


--
-- Name: identity_sessions identity_sessions_access_digest_key; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_sessions
    ADD CONSTRAINT identity_sessions_access_digest_key UNIQUE (access_digest);


--
-- Name: identity_sessions identity_sessions_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_sessions
    ADD CONSTRAINT identity_sessions_pkey PRIMARY KEY (id);


--
-- Name: identity_tenant_wallets identity_tenant_wallets_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_tenant_wallets
    ADD CONSTRAINT identity_tenant_wallets_pkey PRIMARY KEY (tenant_id);


--
-- Name: identity_tenants identity_tenants_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_tenants
    ADD CONSTRAINT identity_tenants_pkey PRIMARY KEY (id);


--
-- Name: identity_tenants identity_tenants_slug_key; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_tenants
    ADD CONSTRAINT identity_tenants_slug_key UNIQUE (slug);


--
-- Name: identity_users identity_users_display_id_key; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_users
    ADD CONSTRAINT identity_users_display_id_key UNIQUE (display_id);


--
-- Name: identity_users identity_users_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_users
    ADD CONSTRAINT identity_users_pkey PRIMARY KEY (id);


--
-- Name: integration_mail_outbox integration_mail_outbox_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.integration_mail_outbox
    ADD CONSTRAINT integration_mail_outbox_pkey PRIMARY KEY (id);


--
-- Name: legal_catalog_state legal_catalog_state_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.legal_catalog_state
    ADD CONSTRAINT legal_catalog_state_pkey PRIMARY KEY (singleton);


--
-- Name: legal_consent_acceptances legal_consent_acceptances_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.legal_consent_acceptances
    ADD CONSTRAINT legal_consent_acceptances_pkey PRIMARY KEY (attempt_id);


--
-- Name: legal_consent_set_items legal_consent_set_items_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.legal_consent_set_items
    ADD CONSTRAINT legal_consent_set_items_pkey PRIMARY KEY (set_id, "position");


--
-- Name: legal_consent_set_items legal_consent_set_items_set_id_slug_key; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.legal_consent_set_items
    ADD CONSTRAINT legal_consent_set_items_set_id_slug_key UNIQUE (set_id, slug);


--
-- Name: legal_consent_sets legal_consent_sets_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.legal_consent_sets
    ADD CONSTRAINT legal_consent_sets_pkey PRIMARY KEY (id);


--
-- Name: legal_document_drafts legal_document_drafts_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.legal_document_drafts
    ADD CONSTRAINT legal_document_drafts_pkey PRIMARY KEY (slug);


--
-- Name: legal_document_releases legal_document_releases_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.legal_document_releases
    ADD CONSTRAINT legal_document_releases_pkey PRIMARY KEY (id);


--
-- Name: legal_document_releases legal_document_releases_slug_id_key; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.legal_document_releases
    ADD CONSTRAINT legal_document_releases_slug_id_key UNIQUE (slug, id);


--
-- Name: legal_document_releases legal_document_releases_slug_version_key; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.legal_document_releases
    ADD CONSTRAINT legal_document_releases_slug_version_key UNIQUE (slug, version);


--
-- Name: legal_documents legal_documents_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.legal_documents
    ADD CONSTRAINT legal_documents_pkey PRIMARY KEY (slug);


--
-- Name: legal_prior_agreement legal_prior_agreement_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.legal_prior_agreement
    ADD CONSTRAINT legal_prior_agreement_pkey PRIMARY KEY (revision);


--
-- Name: legal_publications legal_publications_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.legal_publications
    ADD CONSTRAINT legal_publications_pkey PRIMARY KEY (id);


--
-- Name: legal_publications legal_publications_principal_id_idempotency_key_key; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.legal_publications
    ADD CONSTRAINT legal_publications_principal_id_idempotency_key_key UNIQUE (principal_id, idempotency_key);


--
-- Name: legal_release_pdfs legal_release_pdfs_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.legal_release_pdfs
    ADD CONSTRAINT legal_release_pdfs_pkey PRIMARY KEY (release_id, locale);


--
-- Name: lottery_challenge_limits lottery_challenge_limits_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.lottery_challenge_limits
    ADD CONSTRAINT lottery_challenge_limits_pkey PRIMARY KEY (user_id);


--
-- Name: lottery_challenges lottery_challenges_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.lottery_challenges
    ADD CONSTRAINT lottery_challenges_pkey PRIMARY KEY (id);


--
-- Name: lottery_participants lottery_participants_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.lottery_participants
    ADD CONSTRAINT lottery_participants_pkey PRIMARY KEY (round_id, user_id);


--
-- Name: lottery_rounds lottery_rounds_idempotency_key_key; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.lottery_rounds
    ADD CONSTRAINT lottery_rounds_idempotency_key_key UNIQUE (idempotency_key);


--
-- Name: lottery_rounds lottery_rounds_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.lottery_rounds
    ADD CONSTRAINT lottery_rounds_pkey PRIMARY KEY (id);


--
-- Name: lottery_winners lottery_winners_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.lottery_winners
    ADD CONSTRAINT lottery_winners_pkey PRIMARY KEY (id);


--
-- Name: lottery_winners lottery_winners_round_id_user_id_key; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.lottery_winners
    ADD CONSTRAINT lottery_winners_round_id_user_id_key UNIQUE (round_id, user_id);


--
-- Name: mail_campaigns mail_campaigns_announcement_id_key; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mail_campaigns
    ADD CONSTRAINT mail_campaigns_announcement_id_key UNIQUE (announcement_id);


--
-- Name: mail_campaigns mail_campaigns_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mail_campaigns
    ADD CONSTRAINT mail_campaigns_pkey PRIMARY KEY (id);


--
-- Name: mail_opt_outs mail_opt_outs_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mail_opt_outs
    ADD CONSTRAINT mail_opt_outs_pkey PRIMARY KEY (user_id);


--
-- Name: integration_mail_outbox mail_recipient_uq; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.integration_mail_outbox
    ADD CONSTRAINT mail_recipient_uq UNIQUE (campaign_id, user_id);


--
-- Name: management_test_datasets management_test_datasets_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.management_test_datasets
    ADD CONSTRAINT management_test_datasets_pkey PRIMARY KEY (id);


--
-- Name: model_key_audit_events model_key_audit_events_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.model_key_audit_events
    ADD CONSTRAINT model_key_audit_events_pkey PRIMARY KEY (id);


--
-- Name: model_key_command_receipts model_key_command_receipts_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.model_key_command_receipts
    ADD CONSTRAINT model_key_command_receipts_pkey PRIMARY KEY (actor_kind, actor_id, command, idempotency_key);


--
-- Name: model_key_group_grants model_key_group_grants_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.model_key_group_grants
    ADD CONSTRAINT model_key_group_grants_pkey PRIMARY KEY (tenant_id, user_id, account_group_id);


--
-- Name: model_key_migration_events model_key_migration_events_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.model_key_migration_events
    ADD CONSTRAINT model_key_migration_events_pkey PRIMARY KEY (key_id);


--
-- Name: model_request_leases model_request_leases_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.model_request_leases
    ADD CONSTRAINT model_request_leases_pkey PRIMARY KEY (request_id);


--
-- Name: model_requests model_requests_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.model_requests
    ADD CONSTRAINT model_requests_pkey PRIMARY KEY (id);


--
-- Name: ops_events ops_events_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.ops_events
    ADD CONSTRAINT ops_events_pkey PRIMARY KEY (id);


--
-- Name: outbound_proxies outbound_proxies_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.outbound_proxies
    ADD CONSTRAINT outbound_proxies_pkey PRIMARY KEY (id);


--
-- Name: payment_orders payment_orders_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.payment_orders
    ADD CONSTRAINT payment_orders_pkey PRIMARY KEY (id);


--
-- Name: payment_orders payment_orders_subscription_id_key; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.payment_orders
    ADD CONSTRAINT payment_orders_subscription_id_key UNIQUE (subscription_id);


--
-- Name: payment_orders payment_orders_user_id_idempotency_key_key; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.payment_orders
    ADD CONSTRAINT payment_orders_user_id_idempotency_key_key UNIQUE (user_id, idempotency_key);


--
-- Name: plugin_account_group_resources plugin_account_group_resources_group_id_key; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.plugin_account_group_resources
    ADD CONSTRAINT plugin_account_group_resources_group_id_key UNIQUE (group_id);


--
-- Name: plugin_account_group_resources plugin_account_group_resources_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.plugin_account_group_resources
    ADD CONSTRAINT plugin_account_group_resources_pkey PRIMARY KEY (instance_id, resource_key);


--
-- Name: plugin_artifact_credentials plugin_artifact_credentials_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.plugin_artifact_credentials
    ADD CONSTRAINT plugin_artifact_credentials_pkey PRIMARY KEY (artifact_sha256, credential_id);


--
-- Name: plugin_artifact_platforms plugin_artifact_platforms_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.plugin_artifact_platforms
    ADD CONSTRAINT plugin_artifact_platforms_pkey PRIMARY KEY (plugin_id, version, platform);


--
-- Name: plugin_artifacts plugin_artifacts_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.plugin_artifacts
    ADD CONSTRAINT plugin_artifacts_pkey PRIMARY KEY (sha256);


--
-- Name: plugin_client_api_key_resources plugin_client_api_key_resources_key_id_key; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.plugin_client_api_key_resources
    ADD CONSTRAINT plugin_client_api_key_resources_key_id_key UNIQUE (key_id);


--
-- Name: plugin_client_api_key_resources plugin_client_api_key_resources_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.plugin_client_api_key_resources
    ADD CONSTRAINT plugin_client_api_key_resources_pkey PRIMARY KEY (instance_id, resource_key);


--
-- Name: plugin_instance_secrets plugin_instance_secrets_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.plugin_instance_secrets
    ADD CONSTRAINT plugin_instance_secrets_pkey PRIMARY KEY (instance_id);


--
-- Name: plugin_instances plugin_instances_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.plugin_instances
    ADD CONSTRAINT plugin_instances_pkey PRIMARY KEY (id);


--
-- Name: plugin_source_credentials plugin_source_credentials_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.plugin_source_credentials
    ADD CONSTRAINT plugin_source_credentials_pkey PRIMARY KEY (id);


--
-- Name: plugin_state_generations plugin_state_generations_instance_id_namespace_status_key; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.plugin_state_generations
    ADD CONSTRAINT plugin_state_generations_instance_id_namespace_status_key UNIQUE (instance_id, namespace, status);


--
-- Name: plugin_state_generations plugin_state_generations_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.plugin_state_generations
    ADD CONSTRAINT plugin_state_generations_pkey PRIMARY KEY (id);


--
-- Name: plugin_state_generations plugin_state_generations_transition_id_namespace_key; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.plugin_state_generations
    ADD CONSTRAINT plugin_state_generations_transition_id_namespace_key UNIQUE (transition_id, namespace);


--
-- Name: plugin_state_records plugin_state_records_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.plugin_state_records
    ADD CONSTRAINT plugin_state_records_pkey PRIMARY KEY (generation_id, state_key);


--
-- Name: plugin_update_sources plugin_update_sources_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.plugin_update_sources
    ADD CONSTRAINT plugin_update_sources_pkey PRIMARY KEY (plugin_id);


--
-- Name: plugin_version_configurations plugin_version_configurations_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.plugin_version_configurations
    ADD CONSTRAINT plugin_version_configurations_pkey PRIMARY KEY (instance_id, artifact_sha256);


--
-- Name: provider_accounts provider_accounts_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.provider_accounts
    ADD CONSTRAINT provider_accounts_pkey PRIMARY KEY (id);


--
-- Name: provider_authorization_receipts provider_authorization_receipts_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.provider_authorization_receipts
    ADD CONSTRAINT provider_authorization_receipts_pkey PRIMARY KEY (provider_kind, flow_digest);


--
-- Name: referral_accounts referral_accounts_code_key; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.referral_accounts
    ADD CONSTRAINT referral_accounts_code_key UNIQUE (code);


--
-- Name: referral_accounts referral_accounts_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.referral_accounts
    ADD CONSTRAINT referral_accounts_pkey PRIMARY KEY (user_id);


--
-- Name: referral_invitations referral_invitations_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.referral_invitations
    ADD CONSTRAINT referral_invitations_pkey PRIMARY KEY (invitee_id);


--
-- Name: referral_rebates referral_rebates_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.referral_rebates
    ADD CONSTRAINT referral_rebates_pkey PRIMARY KEY (id);


--
-- Name: referral_rebates referral_rebates_recharge_id_key; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.referral_rebates
    ADD CONSTRAINT referral_rebates_recharge_id_key UNIQUE (recharge_id);


--
-- Name: referral_transfers referral_transfers_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.referral_transfers
    ADD CONSTRAINT referral_transfers_pkey PRIMARY KEY (id);


--
-- Name: referral_transfers referral_transfers_user_id_idempotency_key_key; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.referral_transfers
    ADD CONSTRAINT referral_transfers_user_id_idempotency_key_key UNIQUE (user_id, idempotency_key);


--
-- Name: request_analytics_15m request_analytics_15m_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.request_analytics_15m
    ADD CONSTRAINT request_analytics_15m_pkey PRIMARY KEY (bucket_start, collection, dimensions, outcome);


--
-- Name: request_analytics_1d_counts request_analytics_1d_counts_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.request_analytics_1d_counts
    ADD CONSTRAINT request_analytics_1d_counts_pkey PRIMARY KEY (collection, bucket_start, dimension, outcome, schema_version, histogram_version);


--
-- Name: request_analytics_1h request_analytics_1h_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.request_analytics_1h
    ADD CONSTRAINT request_analytics_1h_pkey PRIMARY KEY (bucket_start, collection, dimensions, outcome);


--
-- Name: request_analytics_build_state request_analytics_build_state_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.request_analytics_build_state
    ADD CONSTRAINT request_analytics_build_state_pkey PRIMARY KEY (singleton);


--
-- Name: request_analytics_facts request_analytics_facts_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.request_analytics_facts
    ADD CONSTRAINT request_analytics_facts_pkey PRIMARY KEY (id);


--
-- Name: request_analytics_pending_buckets request_analytics_pending_buckets_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.request_analytics_pending_buckets
    ADD CONSTRAINT request_analytics_pending_buckets_pkey PRIMARY KEY (bucket_start);


--
-- Name: request_analytics_pending_requests request_analytics_pending_requests_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.request_analytics_pending_requests
    ADD CONSTRAINT request_analytics_pending_requests_pkey PRIMARY KEY (request_id);


--
-- Name: retail_billing_commands retail_billing_commands_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.retail_billing_commands
    ADD CONSTRAINT retail_billing_commands_pkey PRIMARY KEY (operation_id, command, idempotency_key);


--
-- Name: retail_price_book_revisions retail_price_book_revisions_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.retail_price_book_revisions
    ADD CONSTRAINT retail_price_book_revisions_pkey PRIMARY KEY (id);


--
-- Name: retail_price_book_revisions retail_price_book_revisions_revision_no_key; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.retail_price_book_revisions
    ADD CONSTRAINT retail_price_book_revisions_revision_no_key UNIQUE (revision_no);


--
-- Name: retail_price_catalog retail_price_catalog_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.retail_price_catalog
    ADD CONSTRAINT retail_price_catalog_pkey PRIMARY KEY (singleton);


--
-- Name: retail_price_commands retail_price_commands_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.retail_price_commands
    ADD CONSTRAINT retail_price_commands_pkey PRIMARY KEY (actor_principal_id, command, idempotency_key);


--
-- Name: retail_rate_cards retail_rate_cards_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.retail_rate_cards
    ADD CONSTRAINT retail_rate_cards_pkey PRIMARY KEY (id);


--
-- Name: retail_rate_cards retail_rate_cards_revision_id_uq; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.retail_rate_cards
    ADD CONSTRAINT retail_rate_cards_revision_id_uq UNIQUE (revision_id, id);


--
-- Name: retail_rates retail_rates_card_dimension_uq; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.retail_rates
    ADD CONSTRAINT retail_rates_card_dimension_uq UNIQUE (rate_card_id, dimension);


--
-- Name: retail_rates retail_rates_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.retail_rates
    ADD CONSTRAINT retail_rates_pkey PRIMARY KEY (id);


--
-- Name: retail_time_bands retail_time_bands_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.retail_time_bands
    ADD CONSTRAINT retail_time_bands_pkey PRIMARY KEY (revision_id, id);


--
-- Name: runtime_settings runtime_settings_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.runtime_settings
    ADD CONSTRAINT runtime_settings_pkey PRIMARY KEY (id);


--
-- Name: site_settings site_settings_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.site_settings
    ADD CONSTRAINT site_settings_pkey PRIMARY KEY (singleton);


--
-- Name: system_log_changes system_log_changes_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.system_log_changes
    ADD CONSTRAINT system_log_changes_pkey PRIMARY KEY (id);


--
-- Name: system_log_config system_log_config_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.system_log_config
    ADD CONSTRAINT system_log_config_pkey PRIMARY KEY (singleton);


--
-- Name: system_logs system_logs_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.system_logs
    ADD CONSTRAINT system_logs_pkey PRIMARY KEY (id);


--
-- Name: wallet_credit_commands wallet_credit_commands_idempotency_uq; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.wallet_credit_commands
    ADD CONSTRAINT wallet_credit_commands_idempotency_uq UNIQUE (tenant_id, actor_principal_id, idempotency_key);


--
-- Name: wallet_credit_commands wallet_credit_commands_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.wallet_credit_commands
    ADD CONSTRAINT wallet_credit_commands_pkey PRIMARY KEY (id);


--
-- Name: wallet_credit_commands wallet_credit_commands_tenant_id_uq; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.wallet_credit_commands
    ADD CONSTRAINT wallet_credit_commands_tenant_id_uq UNIQUE (tenant_id, id);


--
-- Name: wallet_credit_grants wallet_credit_grants_command_id_key; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.wallet_credit_grants
    ADD CONSTRAINT wallet_credit_grants_command_id_key UNIQUE (command_id);


--
-- Name: wallet_credit_grants wallet_credit_grants_ledger_entry_id_key; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.wallet_credit_grants
    ADD CONSTRAINT wallet_credit_grants_ledger_entry_id_key UNIQUE (ledger_entry_id);


--
-- Name: wallet_credit_grants wallet_credit_grants_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.wallet_credit_grants
    ADD CONSTRAINT wallet_credit_grants_pkey PRIMARY KEY (id);


--
-- Name: wallet_ledger_entries wallet_ledger_entries_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.wallet_ledger_entries
    ADD CONSTRAINT wallet_ledger_entries_pkey PRIMARY KEY (id);


--
-- Name: wallet_ledger_entries wallet_ledger_entries_tenant_id_uq; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.wallet_ledger_entries
    ADD CONSTRAINT wallet_ledger_entries_tenant_id_uq UNIQUE (tenant_id, id);


--
-- Name: workspace_settings workspace_settings_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.workspace_settings
    ADD CONSTRAINT workspace_settings_pkey PRIMARY KEY (kind);


--
-- Name: account_group_accounts_account_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX account_group_accounts_account_idx ON public.account_group_accounts USING btree (provider_account_id, account_group_id);


--
-- Name: account_groups_name_uq; Type: INDEX; Schema: public; Owner: -
--

CREATE UNIQUE INDEX account_groups_name_uq ON public.account_groups USING btree (lower(name));


--
-- Name: admin_audit_events_actor_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX admin_audit_events_actor_idx ON public.admin_audit_events USING btree (actor_admin_user_id) WHERE (actor_admin_user_id IS NOT NULL);


--
-- Name: admin_audit_events_created_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX admin_audit_events_created_idx ON public.admin_audit_events USING btree (created_at DESC, id DESC);


--
-- Name: announcements_active_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX announcements_active_idx ON public.announcements USING btree (status, starts_at, ends_at);


--
-- Name: backup_records_active_uq; Type: INDEX; Schema: public; Owner: -
--

CREATE UNIQUE INDEX backup_records_active_uq ON public.backup_records USING btree ((1)) WHERE (status = ANY (ARRAY['queued'::text, 'dumping'::text, 'uploading'::text]));


--
-- Name: backup_records_created_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX backup_records_created_idx ON public.backup_records USING btree (created_at DESC, id DESC);


--
-- Name: backup_records_object_key_uq; Type: INDEX; Schema: public; Owner: -
--

CREATE UNIQUE INDEX backup_records_object_key_uq ON public.backup_records USING btree (object_key) WHERE (object_key IS NOT NULL);


--
-- Name: backup_records_retention_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX backup_records_retention_idx ON public.backup_records USING btree (expires_at) WHERE ((expires_at IS NOT NULL) AND (status = ANY (ARRAY['completed'::text, 'failed'::text])));


--
-- Name: backup_records_scheduled_completed_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX backup_records_scheduled_completed_idx ON public.backup_records USING btree (completed_at DESC, id DESC) WHERE ((trigger_kind = 'scheduled'::text) AND (status = 'completed'::text));


--
-- Name: backup_records_scheduled_uq; Type: INDEX; Schema: public; Owner: -
--

CREATE UNIQUE INDEX backup_records_scheduled_uq ON public.backup_records USING btree (scheduled_at) WHERE ((trigger_kind = 'scheduled'::text) AND (scheduled_at IS NOT NULL));


--
-- Name: backup_records_status_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX backup_records_status_idx ON public.backup_records USING btree (status, created_at, id);


--
-- Name: billing_reconciliation_open_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX billing_reconciliation_open_idx ON public.billing_reconciliation_cases USING btree (opened_at, operation_id) WHERE (state = 'open'::text);


--
-- Name: billing_reservations_expiry_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX billing_reservations_expiry_idx ON public.billing_reservations USING btree (expires_at, operation_id) WHERE (state = 'held'::text);


--
-- Name: billing_reservations_history_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX billing_reservations_history_idx ON public.billing_reservations USING btree (tenant_id, model_key_id, wallet_tenant_id, account_group_id, requested_public_model_id, service_tier, settled_at DESC, operation_id DESC) WHERE (state = 'settled'::text);


--
-- Name: billing_reservations_operation_tenant_uq; Type: INDEX; Schema: public; Owner: -
--

CREATE UNIQUE INDEX billing_reservations_operation_tenant_uq ON public.billing_reservations USING btree (operation_id, tenant_id);


--
-- Name: billing_reservations_tenant_history_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX billing_reservations_tenant_history_idx ON public.billing_reservations USING btree (tenant_id, created_at DESC, operation_id DESC);


--
-- Name: billing_reservations_wallet_state_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX billing_reservations_wallet_state_idx ON public.billing_reservations USING btree (wallet_tenant_id, state, created_at, operation_id);


--
-- Name: billing_subscription_usage; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX billing_subscription_usage ON public.billing_reservations USING btree (subscription_id, subscription_generation);


--
-- Name: client_api_key_charge_events_client_api_key_id; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX client_api_key_charge_events_client_api_key_id ON public.client_api_key_charge_events USING btree (client_api_key_id);


--
-- Name: client_api_keys_created_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX client_api_keys_created_idx ON public.client_api_keys USING btree (created_at DESC, id DESC);


--
-- Name: client_api_keys_group_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX client_api_keys_group_idx ON public.client_api_keys USING btree (account_group_id, id);


--
-- Name: client_api_keys_owner_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX client_api_keys_owner_idx ON public.client_api_keys USING btree (tenant_id, user_id, id);


--
-- Name: client_api_keys_owner_name_uq; Type: INDEX; Schema: public; Owner: -
--

CREATE UNIQUE INDEX client_api_keys_owner_name_uq ON public.client_api_keys USING btree (tenant_id, user_id, lower(btrim(name))) WHERE ((tenant_id IS NOT NULL) AND (revoked_at IS NULL));


--
-- Name: client_api_keys_pending_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX client_api_keys_pending_idx ON public.client_api_keys USING btree (id) WHERE (tenant_id IS NULL);


--
-- Name: commerce_execution_owner; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX commerce_execution_owner ON public.commerce_execution_charges USING btree (tenant_id, state, completed_at);


--
-- Name: commerce_execution_subscription; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX commerce_execution_subscription ON public.commerce_execution_charges USING btree (subscription_id, subscription_generation);


--
-- Name: commerce_purchases_display_id_key; Type: INDEX; Schema: public; Owner: -
--

CREATE UNIQUE INDEX commerce_purchases_display_id_key ON public.commerce_purchases USING btree (display_id);


--
-- Name: commerce_purchases_order_number_key; Type: INDEX; Schema: public; Owner: -
--

CREATE UNIQUE INDEX commerce_purchases_order_number_key ON public.commerce_purchases USING btree (order_number);


--
-- Name: commerce_redemptions_code; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX commerce_redemptions_code ON public.commerce_redemptions USING btree (code_id, user_id);


--
-- Name: commerce_subscriptions_owner; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX commerce_subscriptions_owner ON public.commerce_subscriptions USING btree (tenant_id, user_id, ends_at);


--
-- Name: content_audit_hits; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX content_audit_hits ON public.content_audit_records USING btree (user_id, created_at) WHERE hit;


--
-- Name: content_audit_recent; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX content_audit_recent ON public.content_audit_records USING btree (created_at DESC);


--
-- Name: content_audit_violation_window; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX content_audit_violation_window ON public.content_audit_violations USING btree (user_id, created_at);


--
-- Name: generated_image_jobs_active; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX generated_image_jobs_active ON public.generated_image_jobs USING btree (created_at) WHERE (status = 'running'::text);


--
-- Name: generated_image_jobs_owner; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX generated_image_jobs_owner ON public.generated_image_jobs USING btree (owner_key_id, created_at DESC);


--
-- Name: identity_audit_events_actor_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX identity_audit_events_actor_idx ON public.identity_audit_events USING btree (actor_id, created_at DESC, id DESC);


--
-- Name: identity_audit_events_tenant_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX identity_audit_events_tenant_idx ON public.identity_audit_events USING btree (tenant_id, created_at DESC, id DESC);


--
-- Name: identity_auth_budgets_expiry_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX identity_auth_budgets_expiry_idx ON public.identity_auth_budgets USING btree (window_start, scope, bucket_digest);


--
-- Name: identity_grant_requests_scope_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX identity_grant_requests_scope_idx ON public.identity_grant_requests USING btree (tenant_id, id);


--
-- Name: identity_grants_lookup_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX identity_grants_lookup_idx ON public.identity_grants USING btree (principal_id, status, expires_at);


--
-- Name: identity_grants_principal_scope_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX identity_grants_principal_scope_idx ON public.identity_grants USING btree (principal_id, tenant_id);


--
-- Name: identity_lifecycle_challenge_active_email_uq; Type: INDEX; Schema: public; Owner: -
--

CREATE UNIQUE INDEX identity_lifecycle_challenge_active_email_uq ON public.identity_lifecycle_challenges USING btree (purpose, email_digest) WHERE (consumed_at IS NULL);


--
-- Name: identity_lifecycle_challenge_expiry_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX identity_lifecycle_challenge_expiry_idx ON public.identity_lifecycle_challenges USING btree (expires_at, id) WHERE (consumed_at IS NULL);


--
-- Name: identity_notification_outbox_pending_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX identity_notification_outbox_pending_idx ON public.identity_notification_outbox USING btree (created_at, id) WHERE (state = 'pending'::text);


--
-- Name: identity_one_admin_key; Type: INDEX; Schema: public; Owner: -
--

CREATE UNIQUE INDEX identity_one_admin_key ON public.identity_sessions USING btree (principal_id) WHERE (is_admin_key AND (revoked_at IS NULL));


--
-- Name: identity_sessions_customer_activity_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX identity_sessions_customer_activity_idx ON public.identity_sessions USING btree (tenant_id, user_id, created_at DESC) WHERE (audience = 'customer'::text);


--
-- Name: identity_sessions_principal_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX identity_sessions_principal_idx ON public.identity_sessions USING btree (principal_id, revoked_at, expires_at);


--
-- Name: identity_sessions_user_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX identity_sessions_user_idx ON public.identity_sessions USING btree (user_id, revoked_at, expires_at);


--
-- Name: identity_users_email_uq; Type: INDEX; Schema: public; Owner: -
--

CREATE UNIQUE INDEX identity_users_email_uq ON public.identity_users USING btree (lower(email));


--
-- Name: identity_users_tenant_id_uq; Type: INDEX; Schema: public; Owner: -
--

CREATE UNIQUE INDEX identity_users_tenant_id_uq ON public.identity_users USING btree (tenant_id, id);


--
-- Name: identity_users_tenant_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX identity_users_tenant_idx ON public.identity_users USING btree (tenant_id, id);


--
-- Name: idx_gemini_account_metadata_channel_ready; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX idx_gemini_account_metadata_channel_ready ON public.gemini_account_metadata USING btree (channel_kind, onboarding_state, google_one_ai_credits_available);


--
-- Name: legal_consent_acceptance_history; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX legal_consent_acceptance_history ON public.legal_consent_acceptances USING btree (accepted_at DESC, attempt_id DESC);


--
-- Name: legal_prior_acceptance_history; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX legal_prior_acceptance_history ON public.identity_agreement_acceptances USING btree (accepted_at DESC, id DESC);


--
-- Name: legal_publication_queue; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX legal_publication_queue ON public.legal_publications USING btree (created_at, id) WHERE (status = ANY (ARRAY['pending'::text, 'rendering'::text]));


--
-- Name: legal_release_history; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX legal_release_history ON public.legal_document_releases USING btree (slug, published_at DESC, id DESC);


--
-- Name: lottery_one_active; Type: INDEX; Schema: public; Owner: -
--

CREATE UNIQUE INDEX lottery_one_active ON public.lottery_rounds USING btree (status) WHERE (status = 'active'::text);


--
-- Name: mail_campaigns_created; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX mail_campaigns_created ON public.mail_campaigns USING btree (created_at DESC, id DESC);


--
-- Name: mail_outbox_due; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX mail_outbox_due ON public.integration_mail_outbox USING btree (((campaign_id IS NOT NULL)), next_attempt_at, id) WHERE ((delivered_at IS NULL) AND (NOT skipped) AND (attempts < 12));


--
-- Name: model_request_leases_expiry_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX model_request_leases_expiry_idx ON public.model_request_leases USING btree (lease_expires_at, request_id);


--
-- Name: model_requests_account_ref_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX model_requests_account_ref_idx ON public.model_requests USING btree (provider_account_ref, started_at DESC, id DESC) WHERE (provider_account_ref IS NOT NULL);


--
-- Name: model_requests_client_ref_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX model_requests_client_ref_idx ON public.model_requests USING btree (client_api_key_ref, started_at DESC, id DESC);


--
-- Name: model_requests_customer_activity_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX model_requests_customer_activity_idx ON public.model_requests USING btree (tenant_id, user_id, started_at DESC) WHERE owns_client_admission;


--
-- Name: model_requests_delivered_account; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX model_requests_delivered_account ON public.model_requests USING btree (provider_account_ref, started_at, id) WHERE ((outcome = 'succeeded'::text) AND (downstream_committed_at IS NOT NULL) AND ((provider_kind IS DISTINCT FROM 'openai'::text) OR (request_kind IS DISTINCT FROM 'prewarm'::text)) AND (((client_transport = 'websocket'::text) AND (client_status_code IS NULL)) OR ((client_status_code >= 200) AND (client_status_code <= 399))) AND ((requested_model_id IS NOT NULL) OR (upstream_model_id IS NOT NULL) OR image_generation_requested OR (input_tokens IS NOT NULL) OR (output_tokens IS NOT NULL) OR (cached_input_tokens IS NOT NULL) OR (cache_write_input_tokens IS NOT NULL) OR (reasoning_output_tokens IS NOT NULL) OR (image_input_tokens IS NOT NULL) OR (image_output_tokens IS NOT NULL) OR (total_tokens IS NOT NULL) OR (cost_amount IS NOT NULL)));


--
-- Name: model_requests_delivered_account_model; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX model_requests_delivered_account_model ON public.model_requests USING btree (provider_account_ref, COALESCE(upstream_model_id, requested_model_id, ''::text), started_at DESC, id DESC) WHERE ((outcome = 'succeeded'::text) AND (downstream_committed_at IS NOT NULL) AND ((provider_kind IS DISTINCT FROM 'openai'::text) OR (request_kind IS DISTINCT FROM 'prewarm'::text)) AND (((client_transport = 'websocket'::text) AND (client_status_code IS NULL)) OR ((client_status_code >= 200) AND (client_status_code <= 399))) AND ((requested_model_id IS NOT NULL) OR (upstream_model_id IS NOT NULL) OR image_generation_requested OR (input_tokens IS NOT NULL) OR (output_tokens IS NOT NULL) OR (cached_input_tokens IS NOT NULL) OR (cache_write_input_tokens IS NOT NULL) OR (reasoning_output_tokens IS NOT NULL) OR (image_input_tokens IS NOT NULL) OR (image_output_tokens IS NOT NULL) OR (total_tokens IS NOT NULL) OR (cost_amount IS NOT NULL)));


--
-- Name: model_requests_delivered_client; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX model_requests_delivered_client ON public.model_requests USING btree (client_api_key_ref, started_at, id) WHERE ((outcome = 'succeeded'::text) AND (downstream_committed_at IS NOT NULL) AND ((provider_kind IS DISTINCT FROM 'openai'::text) OR (request_kind IS DISTINCT FROM 'prewarm'::text)) AND (((client_transport = 'websocket'::text) AND (client_status_code IS NULL)) OR ((client_status_code >= 200) AND (client_status_code <= 399))) AND ((requested_model_id IS NOT NULL) OR (upstream_model_id IS NOT NULL) OR image_generation_requested OR (input_tokens IS NOT NULL) OR (output_tokens IS NOT NULL) OR (cached_input_tokens IS NOT NULL) OR (cache_write_input_tokens IS NOT NULL) OR (reasoning_output_tokens IS NOT NULL) OR (image_input_tokens IS NOT NULL) OR (image_output_tokens IS NOT NULL) OR (total_tokens IS NOT NULL) OR (cost_amount IS NOT NULL)));


--
-- Name: model_requests_delivered_started; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX model_requests_delivered_started ON public.model_requests USING btree (started_at, id) WHERE ((outcome = 'succeeded'::text) AND (downstream_committed_at IS NOT NULL) AND ((provider_kind IS DISTINCT FROM 'openai'::text) OR (request_kind IS DISTINCT FROM 'prewarm'::text)) AND (((client_transport = 'websocket'::text) AND (client_status_code IS NULL)) OR ((client_status_code >= 200) AND (client_status_code <= 399))) AND ((requested_model_id IS NOT NULL) OR (upstream_model_id IS NOT NULL) OR image_generation_requested OR (input_tokens IS NOT NULL) OR (output_tokens IS NOT NULL) OR (cached_input_tokens IS NOT NULL) OR (cache_write_input_tokens IS NOT NULL) OR (reasoning_output_tokens IS NOT NULL) OR (image_input_tokens IS NOT NULL) OR (image_output_tokens IS NOT NULL) OR (total_tokens IS NOT NULL) OR (cost_amount IS NOT NULL)));


--
-- Name: model_requests_forecast_documents; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX model_requests_forecast_documents ON public.model_requests USING btree (provider_account_ref, completed_at DESC, id DESC) INCLUDE (started_at) WHERE ((provider_observation_json IS NOT NULL) AND (outcome <> 'running'::text));


--
-- Name: model_requests_ops_completed; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX model_requests_ops_completed ON public.model_requests USING btree (completed_at, id) WHERE ((error_kind IS NOT NULL) AND (error_kind <> 'cancelled'::text));


--
-- Name: model_requests_outcome_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX model_requests_outcome_idx ON public.model_requests USING btree (outcome, started_at DESC, id DESC);


--
-- Name: model_requests_owner_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX model_requests_owner_idx ON public.model_requests USING btree (tenant_id, user_id, started_at, id) WHERE (tenant_id IS NOT NULL);


--
-- Name: model_requests_pending_continuation_recovery_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX model_requests_pending_continuation_recovery_idx ON public.model_requests USING btree (client_api_key_ref, continuation_affinity_hash, completed_at DESC, id DESC) WHERE ((error_kind = 'continuation_recovery_required'::text) AND (recovered_at IS NULL) AND (continuation_affinity_hash IS NOT NULL));


--
-- Name: model_requests_pending_ws_transport_recovery_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX model_requests_pending_ws_transport_recovery_idx ON public.model_requests USING btree (client_api_key_ref, continuation_affinity_hash, completed_at DESC, id DESC) WHERE ((provider_kind = 'openai'::text) AND (outcome = 'failed'::text) AND (error_kind = 'upstream_unavailable'::text) AND (upstream_transport = 'websocket'::text) AND (upstream_send_state = 'ambiguous'::text) AND (downstream_committed_at IS NULL) AND (recovered_at IS NULL) AND (continuation_affinity_hash IS NOT NULL));


--
-- Name: model_requests_provider_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX model_requests_provider_idx ON public.model_requests USING btree (provider_kind, started_at DESC, id DESC) WHERE (provider_kind IS NOT NULL);


--
-- Name: model_requests_recovery_request_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX model_requests_recovery_request_idx ON public.model_requests USING btree (recovery_request_id) WHERE (recovery_request_id IS NOT NULL);


--
-- Name: model_requests_requested_model_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX model_requests_requested_model_idx ON public.model_requests USING btree (requested_model_id, started_at DESC, id DESC);


--
-- Name: model_requests_retention_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX model_requests_retention_idx ON public.model_requests USING btree (completed_at) WHERE (outcome <> 'running'::text);


--
-- Name: model_requests_started_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX model_requests_started_idx ON public.model_requests USING btree (started_at DESC, id DESC);


--
-- Name: model_requests_upstream_model_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX model_requests_upstream_model_idx ON public.model_requests USING btree (upstream_model_id, started_at DESC, id DESC) WHERE (upstream_model_id IS NOT NULL);


--
-- Name: ops_events_account_ref_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX ops_events_account_ref_idx ON public.ops_events USING btree (provider_account_ref, created_at DESC, id DESC) WHERE (provider_account_ref IS NOT NULL);


--
-- Name: ops_events_created_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX ops_events_created_idx ON public.ops_events USING btree (created_at DESC, id DESC);


--
-- Name: ops_events_request_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX ops_events_request_idx ON public.ops_events USING btree (model_request_id, attempt_index, id);


--
-- Name: ops_events_retention_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX ops_events_retention_idx ON public.ops_events USING btree (created_at) WHERE (model_request_id IS NULL);


--
-- Name: payment_orders_display_id_key; Type: INDEX; Schema: public; Owner: -
--

CREATE UNIQUE INDEX payment_orders_display_id_key ON public.payment_orders USING btree (display_id);


--
-- Name: payment_orders_order_number_key; Type: INDEX; Schema: public; Owner: -
--

CREATE UNIQUE INDEX payment_orders_order_number_key ON public.payment_orders USING btree (order_number);


--
-- Name: payment_orders_provider_trade; Type: INDEX; Schema: public; Owner: -
--

CREATE UNIQUE INDEX payment_orders_provider_trade ON public.payment_orders USING btree (COALESCE((provider_config ->> 'method'::text), 'alipay'::text), seller_id, trade_no) WHERE (trade_no IS NOT NULL);


--
-- Name: payment_orders_user_time; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX payment_orders_user_time ON public.payment_orders USING btree (user_id, created_at DESC);


--
-- Name: plugin_artifact_credentials_credential_id_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX plugin_artifact_credentials_credential_id_idx ON public.plugin_artifact_credentials USING btree (credential_id);


--
-- Name: plugin_artifact_platforms_artifact_sha256_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX plugin_artifact_platforms_artifact_sha256_idx ON public.plugin_artifact_platforms USING btree (artifact_sha256);


--
-- Name: plugin_artifacts_outbound_proxy_id_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX plugin_artifacts_outbound_proxy_id_idx ON public.plugin_artifacts USING btree (outbound_proxy_id);


--
-- Name: plugin_artifacts_plugin_id_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX plugin_artifacts_plugin_id_idx ON public.plugin_artifacts USING btree (plugin_id);


--
-- Name: plugin_instances_artifact_sha256_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX plugin_instances_artifact_sha256_idx ON public.plugin_instances USING btree (artifact_sha256);


--
-- Name: plugin_state_generations_artifact_sha256_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX plugin_state_generations_artifact_sha256_idx ON public.plugin_state_generations USING btree (artifact_sha256);


--
-- Name: plugin_state_generations_source_generation_id_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX plugin_state_generations_source_generation_id_idx ON public.plugin_state_generations USING btree (source_generation_id);


--
-- Name: plugin_update_sources_outbound_proxy_id_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX plugin_update_sources_outbound_proxy_id_idx ON public.plugin_update_sources USING btree (outbound_proxy_id);


--
-- Name: provider_accounts_access_expiry_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX provider_accounts_access_expiry_idx ON public.provider_accounts USING btree (access_token_expires_at, id);


--
-- Name: provider_accounts_credential_state_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX provider_accounts_credential_state_idx ON public.provider_accounts USING btree (credential_state, id);


--
-- Name: provider_accounts_email_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX provider_accounts_email_idx ON public.provider_accounts USING btree (provider_kind, lower(email)) WHERE (email IS NOT NULL);


--
-- Name: provider_accounts_outbound_proxy_id_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX provider_accounts_outbound_proxy_id_idx ON public.provider_accounts USING btree (outbound_proxy_id);


--
-- Name: provider_accounts_reset_credit_due_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX provider_accounts_reset_credit_due_idx ON public.provider_accounts USING btree (reset_credit_next_run_at, id) WHERE (enabled AND ((reset_credit_automation_json ->> 'enabled'::text) = 'true'::text));


--
-- Name: provider_accounts_runtime_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX provider_accounts_runtime_idx ON public.provider_accounts USING btree (provider_kind, enabled, id);


--
-- Name: provider_accounts_upstream_identity_uq; Type: INDEX; Schema: public; Owner: -
--

CREATE UNIQUE INDEX provider_accounts_upstream_identity_uq ON public.provider_accounts USING btree (provider_kind, upstream_user_id, COALESCE(upstream_account_id, ''::text));


--
-- Name: provider_authorization_receipts_expiry_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX provider_authorization_receipts_expiry_idx ON public.provider_authorization_receipts USING btree (expires_at);


--
-- Name: referral_invitations_inviter_history; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX referral_invitations_inviter_history ON public.referral_invitations USING btree (inviter_id, created_at DESC, invitee_id DESC);


--
-- Name: referral_rebates_inviter; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX referral_rebates_inviter ON public.referral_rebates USING btree (inviter_id, available_at);


--
-- Name: referral_rebates_inviter_history; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX referral_rebates_inviter_history ON public.referral_rebates USING btree (inviter_id, created_at DESC, id DESC);


--
-- Name: referral_transfers_user_history; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX referral_transfers_user_history ON public.referral_transfers USING btree (user_id, created_at DESC, id DESC);


--
-- Name: request_analytics_15m_build_cursor; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX request_analytics_15m_build_cursor ON public.request_analytics_15m USING btree (bucket_start, collection COLLATE "C", dimensions COLLATE "C", outcome COLLATE "C");


--
-- Name: request_analytics_15m_collection; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX request_analytics_15m_collection ON public.request_analytics_15m USING btree (collection, bucket_start);


--
-- Name: request_analytics_15m_dimension; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX request_analytics_15m_dimension ON public.request_analytics_15m USING btree (collection, (dimensions[1]), bucket_start);


--
-- Name: request_analytics_15m_rank; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX request_analytics_15m_rank ON public.request_analytics_15m USING btree (collection, bucket_start) INCLUDE (dimensions, outcome, schema_version, histogram_version, request_count) WHERE (collection = ANY (ARRAY['account'::text, 'key'::text]));


--
-- Name: request_analytics_1h_collection; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX request_analytics_1h_collection ON public.request_analytics_1h USING btree (collection, bucket_start);


--
-- Name: request_analytics_1h_dimension; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX request_analytics_1h_dimension ON public.request_analytics_1h USING btree (collection, (dimensions[1]), bucket_start);


--
-- Name: request_analytics_1h_rank; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX request_analytics_1h_rank ON public.request_analytics_1h USING btree (collection, bucket_start) INCLUDE (dimensions, outcome, schema_version, histogram_version, request_count) WHERE (collection = ANY (ARRAY['account'::text, 'key'::text]));


--
-- Name: request_analytics_facts_account; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX request_analytics_facts_account ON public.request_analytics_facts USING btree (provider_account_ref, started_at, id);


--
-- Name: request_analytics_facts_account_completion; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX request_analytics_facts_account_completion ON public.request_analytics_facts USING btree (provider_account_ref, completed_at, started_at) WHERE ((completed_at IS NOT NULL) AND (outcome <> 'running'::text));


--
-- Name: request_analytics_facts_build_cursor; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX request_analytics_facts_build_cursor ON public.request_analytics_facts USING btree (started_at, id COLLATE "C");


--
-- Name: request_analytics_facts_client_response; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX request_analytics_facts_client_response ON public.request_analytics_facts USING hash (client_response_id) WHERE (client_response_id IS NOT NULL);


--
-- Name: request_analytics_facts_delivered_account; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX request_analytics_facts_delivered_account ON public.request_analytics_facts USING btree (provider_account_ref, started_at DESC, id DESC) WHERE ((outcome = 'succeeded'::text) AND (downstream_committed_at IS NOT NULL) AND ((provider_kind IS DISTINCT FROM 'openai'::text) OR (request_kind IS DISTINCT FROM 'prewarm'::text)) AND (((client_transport = 'websocket'::text) AND (client_status_code IS NULL)) OR ((client_status_code >= 200) AND (client_status_code <= 399))) AND ((requested_model_id IS NOT NULL) OR (upstream_model_id IS NOT NULL) OR image_generation_requested OR (input_tokens IS NOT NULL) OR (output_tokens IS NOT NULL) OR (cached_input_tokens IS NOT NULL) OR (cache_write_input_tokens IS NOT NULL) OR (reasoning_output_tokens IS NOT NULL) OR (image_input_tokens IS NOT NULL) OR (image_output_tokens IS NOT NULL) OR (total_tokens IS NOT NULL) OR (cost_amount IS NOT NULL)));


--
-- Name: request_analytics_facts_groups; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX request_analytics_facts_groups ON public.request_analytics_facts USING gin (routing_group_refs);


--
-- Name: request_analytics_facts_key; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX request_analytics_facts_key ON public.request_analytics_facts USING btree (client_api_key_ref, started_at, id);


--
-- Name: request_analytics_facts_started; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX request_analytics_facts_started ON public.request_analytics_facts USING btree (started_at, id);


--
-- Name: request_analytics_facts_upstream_request; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX request_analytics_facts_upstream_request ON public.request_analytics_facts USING hash (upstream_request_id) WHERE (upstream_request_id IS NOT NULL);


--
-- Name: request_analytics_facts_upstream_response; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX request_analytics_facts_upstream_response ON public.request_analytics_facts USING hash (upstream_response_id) WHERE (upstream_response_id IS NOT NULL);


--
-- Name: request_analytics_pending_buckets_age; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX request_analytics_pending_buckets_age ON public.request_analytics_pending_buckets USING btree (oldest_pending_at, bucket_start);


--
-- Name: request_analytics_pending_requests_age; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX request_analytics_pending_requests_age ON public.request_analytics_pending_requests USING btree (oldest_pending_at, request_id);


--
-- Name: retail_price_book_one_published_uq; Type: INDEX; Schema: public; Owner: -
--

CREATE UNIQUE INDEX retail_price_book_one_published_uq ON public.retail_price_book_revisions USING btree (status) WHERE (status = 'published'::text);


--
-- Name: retail_rate_cards_lookup_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX retail_rate_cards_lookup_idx ON public.retail_rate_cards USING btree (revision_id, public_model_id, service_tier, account_group_id);


--
-- Name: retail_rate_cards_selector_uq; Type: INDEX; Schema: public; Owner: -
--

CREATE UNIQUE INDEX retail_rate_cards_selector_uq ON public.retail_rate_cards USING btree (revision_id, COALESCE(account_group_id, ''::text), public_model_id, service_tier, time_band_id, context_min_tokens);


--
-- Name: system_logs_level_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX system_logs_level_idx ON public.system_logs USING btree (level, occurred_at DESC);


--
-- Name: system_logs_request_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX system_logs_request_idx ON public.system_logs USING btree (request_id, occurred_at DESC);


--
-- Name: system_logs_time_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX system_logs_time_idx ON public.system_logs USING btree (occurred_at DESC, id DESC);


--
-- Name: wallet_ledger_entries_idempotency_uq; Type: INDEX; Schema: public; Owner: -
--

CREATE UNIQUE INDEX wallet_ledger_entries_idempotency_uq ON public.wallet_ledger_entries USING btree (tenant_id, idempotency_key);


--
-- Name: wallet_ledger_entries_source_uq; Type: INDEX; Schema: public; Owner: -
--

CREATE UNIQUE INDEX wallet_ledger_entries_source_uq ON public.wallet_ledger_entries USING btree (tenant_id, entry_kind, source_id) WHERE (source_id IS NOT NULL);


--
-- Name: wallet_ledger_entries_tenant_history_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX wallet_ledger_entries_tenant_history_idx ON public.wallet_ledger_entries USING btree (tenant_id, created_at DESC, id DESC);


--
-- Name: wallet_ledger_entries_usage_operation_uq; Type: INDEX; Schema: public; Owner: -
--

CREATE UNIQUE INDEX wallet_ledger_entries_usage_operation_uq ON public.wallet_ledger_entries USING btree (tenant_id, operation_id) WHERE (entry_kind = 'customer_usage'::text);


--
-- Name: billing_reservations aa_subscription_funding; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER aa_subscription_funding BEFORE INSERT OR UPDATE ON public.billing_reservations FOR EACH ROW EXECUTE FUNCTION public.guard_subscription_funding();


--
-- Name: provider_accounts account_group_platform_guard; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER account_group_platform_guard BEFORE UPDATE OF provider_kind ON public.provider_accounts FOR EACH ROW EXECUTE FUNCTION public.guard_group_platform();


--
-- Name: backup_settings backup_schedule_enable_guard; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER backup_schedule_enable_guard BEFORE UPDATE ON public.backup_settings FOR EACH ROW EXECUTE FUNCTION public.guard_backup_storage_enabled();


--
-- Name: backup_records backup_storage_enable_guard; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER backup_storage_enable_guard BEFORE INSERT ON public.backup_records FOR EACH ROW EXECUTE FUNCTION public.guard_backup_storage_enabled();


--
-- Name: billing_usage_components billing_component_complete_receipt; Type: TRIGGER; Schema: public; Owner: -
--

CREATE CONSTRAINT TRIGGER billing_component_complete_receipt AFTER INSERT ON public.billing_usage_components DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION public.check_retail_billing_receipt_components();


--
-- Name: billing_dispatch_evidence billing_dispatch_evidence_append_only; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER billing_dispatch_evidence_append_only BEFORE DELETE OR UPDATE ON public.billing_dispatch_evidence FOR EACH ROW EXECUTE FUNCTION public.reject_customer_billing_evidence_mutation();


--
-- Name: billing_dispatch_evidence billing_dispatch_evidence_open; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER billing_dispatch_evidence_open BEFORE INSERT ON public.billing_dispatch_evidence FOR EACH ROW EXECUTE FUNCTION public.enforce_billing_dispatch_evidence_open();


--
-- Name: billing_dispatch_evidence billing_dispatch_evidence_protocol; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER billing_dispatch_evidence_protocol BEFORE INSERT ON public.billing_dispatch_evidence FOR EACH ROW EXECUTE FUNCTION public.guard_retail_billing_dispatch_evidence();


--
-- Name: billing_dispatch_intents billing_dispatch_intents_append_only; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER billing_dispatch_intents_append_only BEFORE DELETE OR UPDATE ON public.billing_dispatch_intents FOR EACH ROW EXECUTE FUNCTION public.reject_customer_billing_evidence_mutation();


--
-- Name: billing_dispatch_intents billing_dispatch_protocol; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER billing_dispatch_protocol BEFORE INSERT ON public.billing_dispatch_intents FOR EACH ROW EXECUTE FUNCTION public.guard_retail_billing_dispatch_intent();


--
-- Name: billing_dispatch_intents billing_dispatch_requires_hold; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER billing_dispatch_requires_hold BEFORE INSERT ON public.billing_dispatch_intents FOR EACH ROW EXECUTE FUNCTION public.require_open_billing_dispatch();


--
-- Name: billing_usage_receipts billing_receipt_complete_components; Type: TRIGGER; Schema: public; Owner: -
--

CREATE CONSTRAINT TRIGGER billing_receipt_complete_components AFTER INSERT ON public.billing_usage_receipts DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION public.check_retail_billing_receipt_components();


--
-- Name: billing_reconciliation_cases billing_reconciliation_case_consistency; Type: TRIGGER; Schema: public; Owner: -
--

CREATE CONSTRAINT TRIGGER billing_reconciliation_case_consistency AFTER INSERT OR UPDATE ON public.billing_reconciliation_cases DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION public.check_retail_billing_reconciliation_consistency();


--
-- Name: billing_reconciliation_events billing_reconciliation_events_append_only; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER billing_reconciliation_events_append_only BEFORE DELETE OR UPDATE ON public.billing_reconciliation_events FOR EACH ROW EXECUTE FUNCTION public.reject_customer_billing_evidence_mutation();


--
-- Name: billing_reservations billing_reconciliation_reservation_consistency; Type: TRIGGER; Schema: public; Owner: -
--

CREATE CONSTRAINT TRIGGER billing_reconciliation_reservation_consistency AFTER INSERT OR UPDATE ON public.billing_reservations DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION public.check_retail_billing_reconciliation_consistency();


--
-- Name: billing_reconciliation_cases billing_reconciliation_transition; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER billing_reconciliation_transition BEFORE DELETE OR UPDATE ON public.billing_reconciliation_cases FOR EACH ROW EXECUTE FUNCTION public.enforce_billing_reconciliation_transition();


--
-- Name: billing_reservations billing_reservation_effective_price; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER billing_reservation_effective_price BEFORE INSERT ON public.billing_reservations FOR EACH ROW EXECUTE FUNCTION public.enforce_billing_reservation_price();


--
-- Name: billing_reservation_events billing_reservation_events_append_only; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER billing_reservation_events_append_only BEFORE DELETE OR UPDATE ON public.billing_reservation_events FOR EACH ROW EXECUTE FUNCTION public.reject_customer_billing_evidence_mutation();


--
-- Name: billing_reservations billing_reservation_funds; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER billing_reservation_funds BEFORE INSERT OR UPDATE ON public.billing_reservations FOR EACH ROW EXECUTE FUNCTION public.check_wallet_reservation_funds();


--
-- Name: billing_reservations billing_reservation_terminal_evidence; Type: TRIGGER; Schema: public; Owner: -
--

CREATE CONSTRAINT TRIGGER billing_reservation_terminal_evidence AFTER UPDATE ON public.billing_reservations DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION public.enforce_billing_reservation_final_evidence();


--
-- Name: billing_reservations billing_reservation_transition; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER billing_reservation_transition BEFORE DELETE OR UPDATE ON public.billing_reservations FOR EACH ROW EXECUTE FUNCTION public.enforce_billing_reservation_transition();


--
-- Name: billing_reservations billing_reservation_wallet_hold_projection; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER billing_reservation_wallet_hold_projection AFTER INSERT OR UPDATE ON public.billing_reservations FOR EACH ROW EXECUTE FUNCTION public.project_wallet_held_balance();


--
-- Name: billing_usage_components billing_usage_component_price; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER billing_usage_component_price BEFORE INSERT ON public.billing_usage_components FOR EACH ROW EXECUTE FUNCTION public.guard_retail_billing_usage_component();


--
-- Name: billing_usage_components billing_usage_components_append_only; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER billing_usage_components_append_only BEFORE DELETE OR UPDATE ON public.billing_usage_components FOR EACH ROW EXECUTE FUNCTION public.reject_customer_billing_evidence_mutation();


--
-- Name: billing_usage_evidence billing_usage_evidence_append_only; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER billing_usage_evidence_append_only BEFORE DELETE OR UPDATE ON public.billing_usage_evidence FOR EACH ROW EXECUTE FUNCTION public.reject_customer_billing_evidence_mutation();


--
-- Name: billing_usage_evidence billing_usage_evidence_open; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER billing_usage_evidence_open BEFORE INSERT ON public.billing_usage_evidence FOR EACH ROW EXECUTE FUNCTION public.enforce_billing_usage_evidence_open();


--
-- Name: billing_usage_receipts billing_usage_receipt_requires_evidence; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER billing_usage_receipt_requires_evidence BEFORE INSERT ON public.billing_usage_receipts FOR EACH ROW EXECUTE FUNCTION public.enforce_billing_usage_receipt_evidence();


--
-- Name: billing_usage_receipts billing_usage_receipts_append_only; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER billing_usage_receipts_append_only BEFORE DELETE OR UPDATE ON public.billing_usage_receipts FOR EACH ROW EXECUTE FUNCTION public.reject_customer_billing_evidence_mutation();


--
-- Name: client_api_key_charge_events client_budget_commerce; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER client_budget_commerce AFTER INSERT ON public.client_api_key_charge_events FOR EACH ROW EXECUTE FUNCTION public.commerce_record_execution();


--
-- Name: commerce_commands commerce_commands_immutable; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER commerce_commands_immutable BEFORE DELETE OR UPDATE ON public.commerce_commands FOR EACH ROW EXECUTE FUNCTION public.reject_customer_billing_evidence_mutation();


--
-- Name: wallet_ledger_entries commerce_ledger_guard; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER commerce_ledger_guard BEFORE INSERT ON public.wallet_ledger_entries FOR EACH ROW EXECUTE FUNCTION public.guard_commerce_ledger();


--
-- Name: commerce_purchases commerce_purchases_fill_number; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER commerce_purchases_fill_number BEFORE INSERT ON public.commerce_purchases FOR EACH ROW EXECUTE FUNCTION public.fill_commerce_order_number();


--
-- Name: commerce_purchases commerce_purchases_immutable; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER commerce_purchases_immutable BEFORE DELETE OR UPDATE ON public.commerce_purchases FOR EACH ROW EXECUTE FUNCTION public.reject_customer_billing_evidence_mutation();


--
-- Name: commerce_redemptions commerce_redemptions_immutable; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER commerce_redemptions_immutable BEFORE DELETE OR UPDATE ON public.commerce_redemptions FOR EACH ROW EXECUTE FUNCTION public.reject_customer_billing_evidence_mutation();


--
-- Name: confirmed_recharges confirmed_recharges_immutable; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER confirmed_recharges_immutable BEFORE DELETE OR UPDATE ON public.confirmed_recharges FOR EACH ROW EXECUTE FUNCTION public.immutable_engagement_money();


--
-- Name: wallet_credit_grants confirmed_referral_settlement; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER confirmed_referral_settlement AFTER INSERT ON public.wallet_credit_grants FOR EACH ROW EXECUTE FUNCTION public.settle_confirmed_referral();


--
-- Name: wallet_ledger_entries engagement_credit_guard; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER engagement_credit_guard BEFORE INSERT ON public.wallet_ledger_entries FOR EACH ROW EXECUTE FUNCTION public.guard_engagement_credit();


--
-- Name: commerce_execution_charges execution_charge_final_evidence; Type: TRIGGER; Schema: public; Owner: -
--

CREATE CONSTRAINT TRIGGER execution_charge_final_evidence AFTER UPDATE ON public.commerce_execution_charges DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION public.execution_charge_final_evidence();


--
-- Name: commerce_execution_charges execution_charge_immutable; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER execution_charge_immutable BEFORE DELETE OR UPDATE ON public.commerce_execution_charges FOR EACH ROW EXECUTE FUNCTION public.guard_execution_charge();


--
-- Name: wallet_ledger_entries execution_ledger_guard; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER execution_ledger_guard BEFORE INSERT ON public.wallet_ledger_entries FOR EACH ROW EXECUTE FUNCTION public.guard_execution_ledger();


--
-- Name: account_group_accounts group_member_platform_guard; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER group_member_platform_guard BEFORE INSERT OR UPDATE ON public.account_group_accounts FOR EACH ROW EXECUTE FUNCTION public.guard_group_platform();


--
-- Name: account_groups group_platform_guard; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER group_platform_guard BEFORE UPDATE OF platform ON public.account_groups FOR EACH ROW EXECUTE FUNCTION public.guard_group_platform();


--
-- Name: identity_agreement_acceptances identity_agreement_acceptances_immutable; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER identity_agreement_acceptances_immutable BEFORE DELETE OR UPDATE ON public.identity_agreement_acceptances FOR EACH ROW EXECUTE FUNCTION public.reject_identity_consent_mutation();


--
-- Name: identity_agreement_versions identity_agreement_versions_immutable; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER identity_agreement_versions_immutable BEFORE DELETE OR UPDATE ON public.identity_agreement_versions FOR EACH ROW EXECUTE FUNCTION public.reject_identity_consent_mutation();


--
-- Name: identity_audit_events identity_audit_events_no_update; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER identity_audit_events_no_update BEFORE DELETE OR UPDATE ON public.identity_audit_events FOR EACH ROW EXECUTE FUNCTION public.reject_identity_audit_mutation();


--
-- Name: identity_lifecycle_challenges identity_challenge_notification_check; Type: TRIGGER; Schema: public; Owner: -
--

CREATE CONSTRAINT TRIGGER identity_challenge_notification_check AFTER INSERT OR UPDATE ON public.identity_lifecycle_challenges DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION public.check_identity_challenge_notification();


--
-- Name: identity_grant_requests identity_grant_request_guard; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER identity_grant_request_guard BEFORE DELETE OR UPDATE ON public.identity_grant_requests FOR EACH ROW EXECUTE FUNCTION public.identity_guard_grant_request();


--
-- Name: identity_lifecycle_challenges identity_lifecycle_challenge_immutable; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER identity_lifecycle_challenge_immutable BEFORE DELETE OR UPDATE ON public.identity_lifecycle_challenges FOR EACH ROW EXECUTE FUNCTION public.guard_identity_lifecycle_challenge();


--
-- Name: identity_lifecycle_challenges identity_lifecycle_challenge_insert; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER identity_lifecycle_challenge_insert BEFORE INSERT ON public.identity_lifecycle_challenges FOR EACH ROW EXECUTE FUNCTION public.guard_identity_lifecycle_challenge_insert();


--
-- Name: identity_notification_outbox identity_notification_challenge_check; Type: TRIGGER; Schema: public; Owner: -
--

CREATE CONSTRAINT TRIGGER identity_notification_challenge_check AFTER INSERT OR UPDATE ON public.identity_notification_outbox DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION public.check_identity_challenge_notification();


--
-- Name: identity_notification_outbox identity_notification_outbox_guard; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER identity_notification_outbox_guard BEFORE INSERT OR DELETE OR UPDATE ON public.identity_notification_outbox FOR EACH ROW EXECUTE FUNCTION public.guard_identity_notification_outbox();


--
-- Name: identity_users identity_referral_account; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER identity_referral_account AFTER INSERT ON public.identity_users FOR EACH ROW EXECUTE FUNCTION public.create_referral_account();


--
-- Name: identity_registration_policy identity_registration_policy_revision; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER identity_registration_policy_revision BEFORE DELETE OR UPDATE ON public.identity_registration_policy FOR EACH ROW EXECUTE FUNCTION public.guard_identity_registration_policy();


--
-- Name: identity_users identity_user_generation; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER identity_user_generation BEFORE UPDATE ON public.identity_users FOR EACH ROW EXECUTE FUNCTION public.guard_identity_user_generation();


--
-- Name: legal_consent_acceptances legal_consent_acceptance_immutable; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER legal_consent_acceptance_immutable BEFORE DELETE OR UPDATE ON public.legal_consent_acceptances FOR EACH ROW EXECUTE FUNCTION public.reject_identity_consent_mutation();


--
-- Name: legal_consent_set_items legal_consent_membership_immutable; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER legal_consent_membership_immutable BEFORE DELETE OR UPDATE ON public.legal_consent_set_items FOR EACH ROW EXECUTE FUNCTION public.reject_identity_consent_mutation();


--
-- Name: legal_consent_set_items legal_consent_same_publication; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER legal_consent_same_publication BEFORE INSERT ON public.legal_consent_set_items FOR EACH ROW EXECUTE FUNCTION public.check_legal_set_membership_publication();


--
-- Name: legal_consent_sets legal_consent_set_immutable; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER legal_consent_set_immutable BEFORE DELETE OR UPDATE ON public.legal_consent_sets FOR EACH ROW EXECUTE FUNCTION public.reject_identity_consent_mutation();


--
-- Name: legal_release_pdfs legal_pdf_immutable; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER legal_pdf_immutable BEFORE DELETE OR UPDATE ON public.legal_release_pdfs FOR EACH ROW EXECUTE FUNCTION public.reject_identity_consent_mutation();


--
-- Name: legal_release_pdfs legal_pdf_same_publication; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER legal_pdf_same_publication BEFORE INSERT ON public.legal_release_pdfs FOR EACH ROW EXECUTE FUNCTION public.check_legal_pdf_publication();


--
-- Name: legal_prior_agreement legal_prior_agreement_immutable; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER legal_prior_agreement_immutable BEFORE DELETE OR UPDATE ON public.legal_prior_agreement FOR EACH ROW EXECUTE FUNCTION public.reject_identity_consent_mutation();


--
-- Name: legal_document_releases legal_release_immutable; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER legal_release_immutable BEFORE DELETE OR UPDATE ON public.legal_document_releases FOR EACH ROW EXECUTE FUNCTION public.reject_identity_consent_mutation();


--
-- Name: legal_document_releases legal_release_requires_pdfs; Type: TRIGGER; Schema: public; Owner: -
--

CREATE CONSTRAINT TRIGGER legal_release_requires_pdfs AFTER INSERT ON public.legal_document_releases DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION public.check_legal_release_artifacts();


--
-- Name: legal_consent_sets legal_set_requires_membership; Type: TRIGGER; Schema: public; Owner: -
--

CREATE CONSTRAINT TRIGGER legal_set_requires_membership AFTER INSERT ON public.legal_consent_sets DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION public.check_legal_set_membership();


--
-- Name: lottery_winners lottery_winners_immutable; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER lottery_winners_immutable BEFORE DELETE OR UPDATE ON public.lottery_winners FOR EACH ROW EXECUTE FUNCTION public.immutable_engagement_money();


--
-- Name: model_key_audit_events model_key_audit_append_only; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER model_key_audit_append_only BEFORE DELETE OR UPDATE ON public.model_key_audit_events FOR EACH ROW EXECUTE FUNCTION public.reject_model_key_evidence_changes();


--
-- Name: client_api_keys model_key_bindings; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER model_key_bindings BEFORE DELETE OR UPDATE ON public.client_api_keys FOR EACH ROW EXECUTE FUNCTION public.enforce_model_key_bindings();


--
-- Name: model_key_migration_events model_key_migration_append_only; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER model_key_migration_append_only BEFORE DELETE OR UPDATE ON public.model_key_migration_events FOR EACH ROW EXECUTE FUNCTION public.reject_model_key_evidence_changes();


--
-- Name: model_key_command_receipts model_key_receipts_append_only; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER model_key_receipts_append_only BEFORE DELETE OR UPDATE ON public.model_key_command_receipts FOR EACH ROW EXECUTE FUNCTION public.reject_model_key_evidence_changes();


--
-- Name: model_requests model_requests_finish_lease; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER model_requests_finish_lease BEFORE UPDATE ON public.model_requests FOR EACH ROW WHEN (((old.outcome = 'running'::text) AND (new.outcome <> 'running'::text))) EXECUTE FUNCTION public.finish_model_request_lease();


--
-- Name: model_requests model_requests_group_usage; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER model_requests_group_usage AFTER INSERT OR UPDATE OF cost_amount, cost_currency, outcome, downstream_committed_at, client_status_code, request_observation_json ON public.model_requests FOR EACH ROW EXECUTE FUNCTION public.project_group_usage();


--
-- Name: model_requests model_requests_observation_insert; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER model_requests_observation_insert AFTER INSERT ON public.model_requests FOR EACH ROW EXECUTE FUNCTION public.check_model_request_observation();


--
-- Name: model_requests model_requests_observation_update; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER model_requests_observation_update AFTER UPDATE ON public.model_requests FOR EACH ROW WHEN (((old.request_observation_json IS DISTINCT FROM new.request_observation_json) OR (old.completed_at IS DISTINCT FROM new.completed_at) OR (old.continuation_requested IS DISTINCT FROM new.continuation_requested) OR (old.recovered_at IS DISTINCT FROM new.recovered_at) OR (old.recovery_attempt_count IS DISTINCT FROM new.recovery_attempt_count) OR (old.recovery_request_id IS DISTINCT FROM new.recovery_request_id))) EXECUTE FUNCTION public.check_model_request_observation();


--
-- Name: wallet_ledger_entries payment_credit_guard; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER payment_credit_guard BEFORE INSERT ON public.wallet_ledger_entries FOR EACH ROW EXECUTE FUNCTION public.guard_payment_credit();


--
-- Name: payment_orders payment_orders_fill_number; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER payment_orders_fill_number BEFORE INSERT ON public.payment_orders FOR EACH ROW EXECUTE FUNCTION public.fill_commerce_order_number();


--
-- Name: confirmed_recharges payment_referral_settlement; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER payment_referral_settlement AFTER INSERT ON public.confirmed_recharges FOR EACH ROW EXECUTE FUNCTION public.settle_recharge_referral();


--
-- Name: referral_invitations referral_invitations_immutable; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER referral_invitations_immutable BEFORE DELETE OR UPDATE ON public.referral_invitations FOR EACH ROW EXECUTE FUNCTION public.immutable_engagement_money();


--
-- Name: referral_rebates referral_rebates_immutable; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER referral_rebates_immutable BEFORE DELETE OR UPDATE ON public.referral_rebates FOR EACH ROW EXECUTE FUNCTION public.immutable_engagement_money();


--
-- Name: referral_transfers referral_transfers_immutable; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER referral_transfers_immutable BEFORE DELETE OR UPDATE ON public.referral_transfers FOR EACH ROW EXECUTE FUNCTION public.immutable_engagement_money();


--
-- Name: model_requests request_admission_ownership; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER request_admission_ownership BEFORE UPDATE ON public.model_requests FOR EACH ROW EXECUTE FUNCTION public.guard_request_admission_ownership();


--
-- Name: request_analytics_1h request_analytics_1h_1d_counts; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER request_analytics_1h_1d_counts AFTER INSERT OR DELETE OR UPDATE ON public.request_analytics_1h FOR EACH ROW EXECUTE FUNCTION public.sync_request_analytics_1d_counts();


--
-- Name: model_requests request_analytics_delete; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER request_analytics_delete AFTER DELETE ON public.model_requests FOR EACH ROW EXECUTE FUNCTION public.observe_request_analytics_change();


--
-- Name: model_requests request_analytics_insert; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER request_analytics_insert AFTER INSERT ON public.model_requests FOR EACH ROW EXECUTE FUNCTION public.observe_request_analytics_change();


--
-- Name: ops_events request_analytics_ops_delete; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER request_analytics_ops_delete AFTER DELETE ON public.ops_events FOR EACH ROW EXECUTE FUNCTION public.observe_ops_analytics_change();


--
-- Name: ops_events request_analytics_ops_insert; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER request_analytics_ops_insert AFTER INSERT ON public.ops_events FOR EACH ROW EXECUTE FUNCTION public.observe_ops_analytics_change();


--
-- Name: ops_events request_analytics_ops_update; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER request_analytics_ops_update AFTER UPDATE ON public.ops_events FOR EACH ROW WHEN (((old.model_request_id IS DISTINCT FROM new.model_request_id) OR (old.failure_kind IS DISTINCT FROM new.failure_kind) OR (old.status_code IS DISTINCT FROM new.status_code) OR (old.attempt_index IS DISTINCT FROM new.attempt_index))) EXECUTE FUNCTION public.observe_ops_analytics_change();


--
-- Name: model_requests request_analytics_update; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER request_analytics_update AFTER UPDATE ON public.model_requests FOR EACH ROW WHEN (((old.id IS DISTINCT FROM new.id) OR (old.started_at IS DISTINCT FROM new.started_at) OR (old.completed_at IS DISTINCT FROM new.completed_at) OR (old.client_api_key_ref IS DISTINCT FROM new.client_api_key_ref) OR (old.provider_account_ref IS DISTINCT FROM new.provider_account_ref) OR (old.operation IS DISTINCT FROM new.operation) OR (old.provider_kind IS DISTINCT FROM new.provider_kind) OR (old.requested_model_id IS DISTINCT FROM new.requested_model_id) OR (old.upstream_model_id IS DISTINCT FROM new.upstream_model_id) OR (old.outcome IS DISTINCT FROM new.outcome) OR (old.client_status_code IS DISTINCT FROM new.client_status_code) OR (old.upstream_status_code IS DISTINCT FROM new.upstream_status_code) OR (old.client_transport IS DISTINCT FROM new.client_transport) OR (old.upstream_transport IS DISTINCT FROM new.upstream_transport) OR (old.attempt_count IS DISTINCT FROM new.attempt_count) OR (old.client_response_id IS DISTINCT FROM new.client_response_id) OR (old.upstream_response_id IS DISTINCT FROM new.upstream_response_id) OR (old.upstream_request_id IS DISTINCT FROM new.upstream_request_id) OR (old.recovered_at IS DISTINCT FROM new.recovered_at) OR (old.downstream_committed_at IS DISTINCT FROM new.downstream_committed_at) OR (old.request_kind IS DISTINCT FROM new.request_kind) OR (old.image_generation_requested IS DISTINCT FROM new.image_generation_requested) OR (old.image_generation_succeeded IS DISTINCT FROM new.image_generation_succeeded) OR (old.error_kind IS DISTINCT FROM new.error_kind) OR (old.input_tokens IS DISTINCT FROM new.input_tokens) OR (old.output_tokens IS DISTINCT FROM new.output_tokens) OR (old.cached_input_tokens IS DISTINCT FROM new.cached_input_tokens) OR (old.cache_write_input_tokens IS DISTINCT FROM new.cache_write_input_tokens) OR (old.reasoning_output_tokens IS DISTINCT FROM new.reasoning_output_tokens) OR (old.image_input_tokens IS DISTINCT FROM new.image_input_tokens) OR (old.image_output_tokens IS DISTINCT FROM new.image_output_tokens) OR (old.total_tokens IS DISTINCT FROM new.total_tokens) OR (old.cost_source IS DISTINCT FROM new.cost_source) OR (old.cost_currency IS DISTINCT FROM new.cost_currency) OR (old.cost_amount IS DISTINCT FROM new.cost_amount) OR (old.billing_snapshot_json IS DISTINCT FROM new.billing_snapshot_json) OR (old.service_tier IS DISTINCT FROM new.service_tier) OR ((old.request_observation_json -> 'timings'::text) IS DISTINCT FROM (new.request_observation_json -> 'timings'::text)) OR ((old.request_observation_json -> 'scheduling'::text) IS DISTINCT FROM (new.request_observation_json -> 'scheduling'::text)) OR ((old.request_observation_json -> 'routing'::text) IS DISTINCT FROM (new.request_observation_json -> 'routing'::text)))) EXECUTE FUNCTION public.observe_request_analytics_change();


--
-- Name: retail_billing_commands retail_billing_commands_append_only; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER retail_billing_commands_append_only BEFORE DELETE OR UPDATE ON public.retail_billing_commands FOR EACH ROW EXECUTE FUNCTION public.reject_customer_billing_evidence_mutation();


--
-- Name: retail_price_catalog retail_catalog_publication_consistency; Type: TRIGGER; Schema: public; Owner: -
--

CREATE CONSTRAINT TRIGGER retail_catalog_publication_consistency AFTER INSERT OR UPDATE ON public.retail_price_catalog DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION public.check_retail_price_catalog_pointer();


--
-- Name: retail_price_book_revisions retail_price_book_revision_transition; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER retail_price_book_revision_transition BEFORE DELETE OR UPDATE ON public.retail_price_book_revisions FOR EACH ROW EXECUTE FUNCTION public.enforce_retail_price_revision_transition();


--
-- Name: retail_price_catalog retail_price_catalog_version; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER retail_price_catalog_version BEFORE DELETE OR UPDATE ON public.retail_price_catalog FOR EACH ROW EXECUTE FUNCTION public.guard_retail_price_catalog();


--
-- Name: retail_price_commands retail_price_commands_append_only; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER retail_price_commands_append_only BEFORE DELETE OR UPDATE ON public.retail_price_commands FOR EACH ROW EXECUTE FUNCTION public.reject_customer_billing_evidence_mutation();


--
-- Name: retail_price_book_revisions retail_price_revision_guard; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER retail_price_revision_guard BEFORE INSERT OR UPDATE ON public.retail_price_book_revisions FOR EACH ROW EXECUTE FUNCTION public.guard_retail_price_revision();


--
-- Name: retail_rate_cards retail_rate_card_draft_only; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER retail_rate_card_draft_only BEFORE INSERT OR DELETE OR UPDATE ON public.retail_rate_cards FOR EACH ROW EXECUTE FUNCTION public.enforce_retail_price_book_draft();


--
-- Name: retail_rates retail_rate_draft_only; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER retail_rate_draft_only BEFORE INSERT OR DELETE OR UPDATE ON public.retail_rates FOR EACH ROW EXECUTE FUNCTION public.enforce_retail_rate_draft();


--
-- Name: retail_price_book_revisions retail_revision_publication_consistency; Type: TRIGGER; Schema: public; Owner: -
--

CREATE CONSTRAINT TRIGGER retail_revision_publication_consistency AFTER INSERT OR UPDATE ON public.retail_price_book_revisions DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION public.check_retail_price_catalog_pointer();


--
-- Name: retail_time_bands retail_time_band_draft_only; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER retail_time_band_draft_only BEFORE INSERT OR DELETE OR UPDATE ON public.retail_time_bands FOR EACH ROW EXECUTE FUNCTION public.enforce_retail_price_book_draft();


--
-- Name: commerce_subscription_charges subscription_charge_evidence; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER subscription_charge_evidence BEFORE INSERT ON public.commerce_subscription_charges FOR EACH ROW EXECUTE FUNCTION public.guard_subscription_charge();


--
-- Name: commerce_subscription_charges subscription_charges_immutable; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER subscription_charges_immutable BEFORE DELETE OR UPDATE ON public.commerce_subscription_charges FOR EACH ROW EXECUTE FUNCTION public.reject_customer_billing_evidence_mutation();


--
-- Name: wallet_credit_commands wallet_credit_command_active_session; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER wallet_credit_command_active_session BEFORE INSERT ON public.wallet_credit_commands FOR EACH ROW EXECUTE FUNCTION public.enforce_wallet_credit_command_session();


--
-- Name: wallet_credit_commands wallet_credit_commands_append_only; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER wallet_credit_commands_append_only BEFORE DELETE OR UPDATE ON public.wallet_credit_commands FOR EACH ROW EXECUTE FUNCTION public.reject_customer_billing_evidence_mutation();


--
-- Name: wallet_credit_grants wallet_credit_grant_matches_ledger; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER wallet_credit_grant_matches_ledger BEFORE INSERT ON public.wallet_credit_grants FOR EACH ROW EXECUTE FUNCTION public.enforce_wallet_credit_grant();


--
-- Name: wallet_credit_grants wallet_credit_grants_append_only; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER wallet_credit_grants_append_only BEFORE DELETE OR UPDATE ON public.wallet_credit_grants FOR EACH ROW EXECUTE FUNCTION public.reject_customer_billing_evidence_mutation();


--
-- Name: wallet_ledger_entries wallet_ledger_entries_append_only; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER wallet_ledger_entries_append_only BEFORE DELETE OR UPDATE ON public.wallet_ledger_entries FOR EACH ROW EXECUTE FUNCTION public.reject_customer_billing_evidence_mutation();


--
-- Name: wallet_ledger_entries wallet_ledger_projects_balance; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER wallet_ledger_projects_balance AFTER INSERT ON public.wallet_ledger_entries FOR EACH ROW EXECUTE FUNCTION public.enforce_wallet_ledger_entry();


--
-- Name: wallet_ledger_entries wallet_registration_gift_guard; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER wallet_registration_gift_guard BEFORE INSERT ON public.wallet_ledger_entries FOR EACH ROW EXECUTE FUNCTION public.guard_registration_gift();


--
-- Name: billing_reservations zz_billing_reservation_contract; Type: TRIGGER; Schema: public; Owner: -
--

CREATE TRIGGER zz_billing_reservation_contract BEFORE INSERT OR UPDATE ON public.billing_reservations FOR EACH ROW EXECUTE FUNCTION public.guard_retail_billing_reservation_contract();


--
-- Name: wallet_ledger_entries zz_commerce_credit_settlement; Type: TRIGGER; Schema: public; Owner: -
--

CREATE CONSTRAINT TRIGGER zz_commerce_credit_settlement AFTER INSERT ON public.wallet_ledger_entries DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION public.commerce_credit_settlement();


--
-- Name: account_group_accounts account_group_accounts_account_fk; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.account_group_accounts
    ADD CONSTRAINT account_group_accounts_account_fk FOREIGN KEY (provider_account_id) REFERENCES public.provider_accounts(id) ON UPDATE RESTRICT ON DELETE CASCADE;


--
-- Name: account_group_accounts account_group_accounts_group_fk; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.account_group_accounts
    ADD CONSTRAINT account_group_accounts_group_fk FOREIGN KEY (account_group_id) REFERENCES public.account_groups(id) ON UPDATE RESTRICT ON DELETE CASCADE;


--
-- Name: admin_audit_events admin_audit_events_actor_fk; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.admin_audit_events
    ADD CONSTRAINT admin_audit_events_actor_fk FOREIGN KEY (actor_admin_user_id) REFERENCES public.admin_users(id) ON UPDATE RESTRICT ON DELETE SET NULL;


--
-- Name: announcement_reads announcement_reads_announcement_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.announcement_reads
    ADD CONSTRAINT announcement_reads_announcement_id_fkey FOREIGN KEY (announcement_id) REFERENCES public.announcements(id) ON DELETE CASCADE;


--
-- Name: announcement_reads announcement_reads_user_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.announcement_reads
    ADD CONSTRAINT announcement_reads_user_id_fkey FOREIGN KEY (user_id) REFERENCES public.identity_users(id) ON DELETE CASCADE;


--
-- Name: announcements announcements_created_by_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.announcements
    ADD CONSTRAINT announcements_created_by_fkey FOREIGN KEY (created_by) REFERENCES public.identity_management_principals(id);


--
-- Name: billing_dispatch_evidence billing_dispatch_evidence_intent_fk; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.billing_dispatch_evidence
    ADD CONSTRAINT billing_dispatch_evidence_intent_fk FOREIGN KEY (operation_id, attempt_number) REFERENCES public.billing_dispatch_intents(operation_id, attempt_number) ON DELETE RESTRICT;


--
-- Name: billing_dispatch_evidence billing_dispatch_evidence_operation_fk; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.billing_dispatch_evidence
    ADD CONSTRAINT billing_dispatch_evidence_operation_fk FOREIGN KEY (operation_id, tenant_id) REFERENCES public.billing_reservations(operation_id, tenant_id) ON DELETE RESTRICT;


--
-- Name: billing_dispatch_intents billing_dispatch_intents_operation_fk; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.billing_dispatch_intents
    ADD CONSTRAINT billing_dispatch_intents_operation_fk FOREIGN KEY (operation_id, tenant_id) REFERENCES public.billing_reservations(operation_id, tenant_id) ON DELETE RESTRICT;


--
-- Name: billing_reconciliation_cases billing_reconciliation_cases_operation_fk; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.billing_reconciliation_cases
    ADD CONSTRAINT billing_reconciliation_cases_operation_fk FOREIGN KEY (operation_id, tenant_id) REFERENCES public.billing_reservations(operation_id, tenant_id) ON DELETE RESTRICT;


--
-- Name: billing_reconciliation_cases billing_reconciliation_cases_resolved_by_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.billing_reconciliation_cases
    ADD CONSTRAINT billing_reconciliation_cases_resolved_by_fkey FOREIGN KEY (resolved_by) REFERENCES public.identity_management_principals(id) ON DELETE RESTRICT;


--
-- Name: billing_reconciliation_events billing_reconciliation_events_case_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.billing_reconciliation_events
    ADD CONSTRAINT billing_reconciliation_events_case_id_fkey FOREIGN KEY (case_id) REFERENCES public.billing_reconciliation_cases(id) ON DELETE RESTRICT;


--
-- Name: billing_reservation_events billing_reservation_events_operation_fk; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.billing_reservation_events
    ADD CONSTRAINT billing_reservation_events_operation_fk FOREIGN KEY (operation_id, tenant_id) REFERENCES public.billing_reservations(operation_id, tenant_id) ON DELETE RESTRICT;


--
-- Name: billing_reservations billing_reservations_account_group_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.billing_reservations
    ADD CONSTRAINT billing_reservations_account_group_id_fkey FOREIGN KEY (account_group_id) REFERENCES public.account_groups(id) ON DELETE RESTRICT;


--
-- Name: billing_reservations billing_reservations_model_key_owner_fk; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.billing_reservations
    ADD CONSTRAINT billing_reservations_model_key_owner_fk FOREIGN KEY (model_key_id, tenant_id, user_id, wallet_tenant_id, account_group_id) REFERENCES public.client_api_keys(id, tenant_id, user_id, wallet_tenant_id, account_group_id) ON DELETE RESTRICT;


--
-- Name: billing_reservations billing_reservations_owner_fk; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.billing_reservations
    ADD CONSTRAINT billing_reservations_owner_fk FOREIGN KEY (tenant_id, user_id) REFERENCES public.identity_users(tenant_id, id) ON DELETE RESTRICT;


--
-- Name: billing_reservations billing_reservations_price_card_fk; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.billing_reservations
    ADD CONSTRAINT billing_reservations_price_card_fk FOREIGN KEY (price_revision_id, rate_card_id) REFERENCES public.retail_rate_cards(revision_id, id) ON DELETE RESTRICT;


--
-- Name: billing_reservations billing_reservations_price_revision_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.billing_reservations
    ADD CONSTRAINT billing_reservations_price_revision_id_fkey FOREIGN KEY (price_revision_id) REFERENCES public.retail_price_book_revisions(id) ON DELETE RESTRICT;


--
-- Name: billing_reservations billing_reservations_tenant_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.billing_reservations
    ADD CONSTRAINT billing_reservations_tenant_id_fkey FOREIGN KEY (tenant_id) REFERENCES public.identity_tenants(id) ON DELETE RESTRICT;


--
-- Name: billing_reservations billing_reservations_wallet_tenant_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.billing_reservations
    ADD CONSTRAINT billing_reservations_wallet_tenant_id_fkey FOREIGN KEY (wallet_tenant_id) REFERENCES public.identity_tenant_wallets(tenant_id) ON DELETE RESTRICT;


--
-- Name: billing_reservations billing_subscription_owner_fk; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.billing_reservations
    ADD CONSTRAINT billing_subscription_owner_fk FOREIGN KEY (subscription_id, tenant_id, user_id) REFERENCES public.commerce_subscriptions(id, tenant_id, user_id);


--
-- Name: billing_usage_components billing_usage_components_rate_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.billing_usage_components
    ADD CONSTRAINT billing_usage_components_rate_id_fkey FOREIGN KEY (rate_id) REFERENCES public.retail_rates(id) ON DELETE RESTRICT;


--
-- Name: billing_usage_components billing_usage_components_receipt_fk; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.billing_usage_components
    ADD CONSTRAINT billing_usage_components_receipt_fk FOREIGN KEY (operation_id, tenant_id) REFERENCES public.billing_usage_receipts(operation_id, tenant_id) ON DELETE RESTRICT;


--
-- Name: billing_usage_evidence billing_usage_evidence_operation_fk; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.billing_usage_evidence
    ADD CONSTRAINT billing_usage_evidence_operation_fk FOREIGN KEY (operation_id, tenant_id) REFERENCES public.billing_reservations(operation_id, tenant_id) ON DELETE RESTRICT;


--
-- Name: billing_usage_receipts billing_usage_receipts_evidence_fk; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.billing_usage_receipts
    ADD CONSTRAINT billing_usage_receipts_evidence_fk FOREIGN KEY (operation_id, tenant_id, usage_evidence_sequence) REFERENCES public.billing_usage_evidence(operation_id, tenant_id, evidence_sequence) ON DELETE RESTRICT;


--
-- Name: billing_usage_receipts billing_usage_receipts_operation_fk; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.billing_usage_receipts
    ADD CONSTRAINT billing_usage_receipts_operation_fk FOREIGN KEY (operation_id, tenant_id) REFERENCES public.billing_reservations(operation_id, tenant_id) ON DELETE RESTRICT;


--
-- Name: billing_usage_receipts billing_usage_receipts_price_revision_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.billing_usage_receipts
    ADD CONSTRAINT billing_usage_receipts_price_revision_id_fkey FOREIGN KEY (price_revision_id) REFERENCES public.retail_price_book_revisions(id) ON DELETE RESTRICT;


--
-- Name: client_api_key_budget_windows client_api_key_budget_windows_client_api_key_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.client_api_key_budget_windows
    ADD CONSTRAINT client_api_key_budget_windows_client_api_key_id_fkey FOREIGN KEY (client_api_key_id) REFERENCES public.client_api_keys(id) ON DELETE CASCADE;


--
-- Name: client_api_key_charge_events client_api_key_charge_events_client_api_key_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.client_api_key_charge_events
    ADD CONSTRAINT client_api_key_charge_events_client_api_key_id_fkey FOREIGN KEY (client_api_key_id) REFERENCES public.client_api_keys(id) ON DELETE CASCADE;


--
-- Name: client_api_keys client_api_keys_account_group_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.client_api_keys
    ADD CONSTRAINT client_api_keys_account_group_id_fkey FOREIGN KEY (account_group_id) REFERENCES public.account_groups(id) ON DELETE RESTRICT;


--
-- Name: client_api_keys client_api_keys_owner_fk; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.client_api_keys
    ADD CONSTRAINT client_api_keys_owner_fk FOREIGN KEY (tenant_id, user_id) REFERENCES public.identity_users(tenant_id, id) ON DELETE RESTRICT;


--
-- Name: client_api_keys client_api_keys_supersedes_key_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.client_api_keys
    ADD CONSTRAINT client_api_keys_supersedes_key_id_fkey FOREIGN KEY (supersedes_key_id) REFERENCES public.client_api_keys(id) ON DELETE RESTRICT;


--
-- Name: client_api_keys client_api_keys_tenant_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.client_api_keys
    ADD CONSTRAINT client_api_keys_tenant_id_fkey FOREIGN KEY (tenant_id) REFERENCES public.identity_tenants(id) ON DELETE RESTRICT;


--
-- Name: client_api_keys client_api_keys_wallet_tenant_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.client_api_keys
    ADD CONSTRAINT client_api_keys_wallet_tenant_id_fkey FOREIGN KEY (wallet_tenant_id) REFERENCES public.identity_tenant_wallets(tenant_id) ON DELETE RESTRICT;


--
-- Name: commerce_codes commerce_codes_plan_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.commerce_codes
    ADD CONSTRAINT commerce_codes_plan_id_fkey FOREIGN KEY (plan_id) REFERENCES public.commerce_plans(id);


--
-- Name: commerce_execution_charges commerce_execution_charges_subscription_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.commerce_execution_charges
    ADD CONSTRAINT commerce_execution_charges_subscription_id_fkey FOREIGN KEY (subscription_id) REFERENCES public.commerce_subscriptions(id);


--
-- Name: commerce_execution_charges commerce_execution_charges_tenant_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.commerce_execution_charges
    ADD CONSTRAINT commerce_execution_charges_tenant_id_fkey FOREIGN KEY (tenant_id) REFERENCES public.identity_tenants(id);


--
-- Name: commerce_execution_charges commerce_execution_charges_tenant_id_user_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.commerce_execution_charges
    ADD CONSTRAINT commerce_execution_charges_tenant_id_user_id_fkey FOREIGN KEY (tenant_id, user_id) REFERENCES public.identity_users(tenant_id, id);


--
-- Name: commerce_purchases commerce_purchases_subscription_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.commerce_purchases
    ADD CONSTRAINT commerce_purchases_subscription_id_fkey FOREIGN KEY (subscription_id) REFERENCES public.commerce_subscriptions(id);


--
-- Name: commerce_purchases commerce_purchases_tenant_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.commerce_purchases
    ADD CONSTRAINT commerce_purchases_tenant_id_fkey FOREIGN KEY (tenant_id) REFERENCES public.identity_tenants(id);


--
-- Name: commerce_purchases commerce_purchases_user_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.commerce_purchases
    ADD CONSTRAINT commerce_purchases_user_id_fkey FOREIGN KEY (user_id) REFERENCES public.identity_users(id);


--
-- Name: commerce_redemptions commerce_redemptions_code_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.commerce_redemptions
    ADD CONSTRAINT commerce_redemptions_code_id_fkey FOREIGN KEY (code_id) REFERENCES public.commerce_codes(id);


--
-- Name: commerce_redemptions commerce_redemptions_subscription_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.commerce_redemptions
    ADD CONSTRAINT commerce_redemptions_subscription_id_fkey FOREIGN KEY (subscription_id) REFERENCES public.commerce_subscriptions(id);


--
-- Name: commerce_redemptions commerce_redemptions_tenant_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.commerce_redemptions
    ADD CONSTRAINT commerce_redemptions_tenant_id_fkey FOREIGN KEY (tenant_id) REFERENCES public.identity_tenants(id);


--
-- Name: commerce_redemptions commerce_redemptions_user_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.commerce_redemptions
    ADD CONSTRAINT commerce_redemptions_user_id_fkey FOREIGN KEY (user_id) REFERENCES public.identity_users(id);


--
-- Name: commerce_subscription_charges commerce_subscription_charges_operation_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.commerce_subscription_charges
    ADD CONSTRAINT commerce_subscription_charges_operation_id_fkey FOREIGN KEY (operation_id) REFERENCES public.billing_reservations(operation_id);


--
-- Name: commerce_subscription_charges commerce_subscription_charges_subscription_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.commerce_subscription_charges
    ADD CONSTRAINT commerce_subscription_charges_subscription_id_fkey FOREIGN KEY (subscription_id) REFERENCES public.commerce_subscriptions(id);


--
-- Name: commerce_subscription_charges commerce_subscription_charges_tenant_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.commerce_subscription_charges
    ADD CONSTRAINT commerce_subscription_charges_tenant_id_fkey FOREIGN KEY (tenant_id) REFERENCES public.identity_tenants(id);


--
-- Name: commerce_subscriptions commerce_subscriptions_plan_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.commerce_subscriptions
    ADD CONSTRAINT commerce_subscriptions_plan_id_fkey FOREIGN KEY (plan_id) REFERENCES public.commerce_plans(id);


--
-- Name: commerce_subscriptions commerce_subscriptions_tenant_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.commerce_subscriptions
    ADD CONSTRAINT commerce_subscriptions_tenant_id_fkey FOREIGN KEY (tenant_id) REFERENCES public.identity_tenants(id);


--
-- Name: commerce_subscriptions commerce_subscriptions_user_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.commerce_subscriptions
    ADD CONSTRAINT commerce_subscriptions_user_id_fkey FOREIGN KEY (user_id) REFERENCES public.identity_users(id);


--
-- Name: confirmed_recharges confirmed_recharges_tenant_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.confirmed_recharges
    ADD CONSTRAINT confirmed_recharges_tenant_id_fkey FOREIGN KEY (tenant_id) REFERENCES public.identity_tenants(id);


--
-- Name: content_audit_notifications content_audit_notifications_record_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.content_audit_notifications
    ADD CONSTRAINT content_audit_notifications_record_id_fkey FOREIGN KEY (record_id) REFERENCES public.content_audit_records(id) ON DELETE CASCADE;


--
-- Name: content_audit_records content_audit_records_user_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.content_audit_records
    ADD CONSTRAINT content_audit_records_user_id_fkey FOREIGN KEY (user_id) REFERENCES public.identity_users(id);


--
-- Name: content_audit_violations content_audit_violations_user_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.content_audit_violations
    ADD CONSTRAINT content_audit_violations_user_id_fkey FOREIGN KEY (user_id) REFERENCES public.identity_users(id);


--
-- Name: gemini_account_metadata gemini_account_metadata_account_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.gemini_account_metadata
    ADD CONSTRAINT gemini_account_metadata_account_id_fkey FOREIGN KEY (account_id) REFERENCES public.provider_accounts(id) ON DELETE CASCADE;


--
-- Name: identity_agreement_acceptances identity_agreement_acceptances_revision_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_agreement_acceptances
    ADD CONSTRAINT identity_agreement_acceptances_revision_fkey FOREIGN KEY (revision) REFERENCES public.identity_agreement_versions(revision);


--
-- Name: identity_agreement_acceptances identity_agreement_acceptances_user_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_agreement_acceptances
    ADD CONSTRAINT identity_agreement_acceptances_user_id_fkey FOREIGN KEY (user_id) REFERENCES public.identity_users(id);


--
-- Name: identity_audit_events identity_audit_events_tenant_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_audit_events
    ADD CONSTRAINT identity_audit_events_tenant_id_fkey FOREIGN KEY (tenant_id) REFERENCES public.identity_tenants(id) ON DELETE RESTRICT;


--
-- Name: identity_external_identities identity_external_identities_user_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_external_identities
    ADD CONSTRAINT identity_external_identities_user_id_fkey FOREIGN KEY (user_id) REFERENCES public.identity_users(id);


--
-- Name: identity_grant_requests identity_grant_requests_decision_by_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_grant_requests
    ADD CONSTRAINT identity_grant_requests_decision_by_fkey FOREIGN KEY (decision_by) REFERENCES public.identity_management_principals(id) ON DELETE RESTRICT;


--
-- Name: identity_grant_requests identity_grant_requests_grant_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_grant_requests
    ADD CONSTRAINT identity_grant_requests_grant_id_fkey FOREIGN KEY (grant_id) REFERENCES public.identity_grants(id) ON DELETE RESTRICT;


--
-- Name: identity_grant_requests identity_grant_requests_principal_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_grant_requests
    ADD CONSTRAINT identity_grant_requests_principal_id_fkey FOREIGN KEY (principal_id) REFERENCES public.identity_management_principals(id) ON DELETE RESTRICT;


--
-- Name: identity_grant_requests identity_grant_requests_requester_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_grant_requests
    ADD CONSTRAINT identity_grant_requests_requester_id_fkey FOREIGN KEY (requester_id) REFERENCES public.identity_management_principals(id) ON DELETE RESTRICT;


--
-- Name: identity_grant_requests identity_grant_requests_role_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_grant_requests
    ADD CONSTRAINT identity_grant_requests_role_id_fkey FOREIGN KEY (role_id) REFERENCES public.identity_roles(id) ON DELETE RESTRICT;


--
-- Name: identity_grant_requests identity_grant_requests_tenant_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_grant_requests
    ADD CONSTRAINT identity_grant_requests_tenant_id_fkey FOREIGN KEY (tenant_id) REFERENCES public.identity_tenants(id) ON DELETE RESTRICT;


--
-- Name: identity_grants identity_grants_principal_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_grants
    ADD CONSTRAINT identity_grants_principal_id_fkey FOREIGN KEY (principal_id) REFERENCES public.identity_management_principals(id) ON DELETE RESTRICT;


--
-- Name: identity_grants identity_grants_tenant_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_grants
    ADD CONSTRAINT identity_grants_tenant_id_fkey FOREIGN KEY (tenant_id) REFERENCES public.identity_tenants(id) ON DELETE RESTRICT;


--
-- Name: identity_lifecycle_challenges identity_lifecycle_challenge_owner_fk; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_lifecycle_challenges
    ADD CONSTRAINT identity_lifecycle_challenge_owner_fk FOREIGN KEY (tenant_id, user_id) REFERENCES public.identity_users(tenant_id, id) ON DELETE RESTRICT;


--
-- Name: identity_notification_outbox identity_notification_outbox_challenge_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_notification_outbox
    ADD CONSTRAINT identity_notification_outbox_challenge_id_fkey FOREIGN KEY (challenge_id) REFERENCES public.identity_lifecycle_challenges(id) ON DELETE RESTRICT;


--
-- Name: identity_profile_avatars identity_profile_avatars_customer_fk; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_profile_avatars
    ADD CONSTRAINT identity_profile_avatars_customer_fk FOREIGN KEY (tenant_id, user_id) REFERENCES public.identity_users(tenant_id, id) ON DELETE RESTRICT;


--
-- Name: identity_profile_avatars identity_profile_avatars_principal_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_profile_avatars
    ADD CONSTRAINT identity_profile_avatars_principal_id_fkey FOREIGN KEY (principal_id) REFERENCES public.identity_management_principals(id) ON DELETE RESTRICT;


--
-- Name: identity_sessions identity_sessions_customer_user_fk; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_sessions
    ADD CONSTRAINT identity_sessions_customer_user_fk FOREIGN KEY (tenant_id, user_id) REFERENCES public.identity_users(tenant_id, id) ON DELETE RESTRICT;


--
-- Name: identity_sessions identity_sessions_principal_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_sessions
    ADD CONSTRAINT identity_sessions_principal_id_fkey FOREIGN KEY (principal_id) REFERENCES public.identity_management_principals(id) ON DELETE RESTRICT;


--
-- Name: identity_sessions identity_sessions_tenant_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_sessions
    ADD CONSTRAINT identity_sessions_tenant_id_fkey FOREIGN KEY (tenant_id) REFERENCES public.identity_tenants(id) ON DELETE RESTRICT;


--
-- Name: identity_tenant_wallets identity_tenant_wallets_tenant_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_tenant_wallets
    ADD CONSTRAINT identity_tenant_wallets_tenant_id_fkey FOREIGN KEY (tenant_id) REFERENCES public.identity_tenants(id) ON DELETE RESTRICT;


--
-- Name: identity_users identity_users_tenant_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_users
    ADD CONSTRAINT identity_users_tenant_id_fkey FOREIGN KEY (tenant_id) REFERENCES public.identity_tenants(id) ON DELETE RESTRICT;


--
-- Name: integration_mail_outbox integration_mail_outbox_campaign_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.integration_mail_outbox
    ADD CONSTRAINT integration_mail_outbox_campaign_id_fkey FOREIGN KEY (campaign_id) REFERENCES public.mail_campaigns(id);


--
-- Name: integration_mail_outbox integration_mail_outbox_user_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.integration_mail_outbox
    ADD CONSTRAINT integration_mail_outbox_user_id_fkey FOREIGN KEY (user_id) REFERENCES public.identity_users(id);


--
-- Name: legal_catalog_state legal_catalog_state_consent_set_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.legal_catalog_state
    ADD CONSTRAINT legal_catalog_state_consent_set_id_fkey FOREIGN KEY (consent_set_id) REFERENCES public.legal_consent_sets(id);


--
-- Name: legal_consent_acceptances legal_consent_acceptances_set_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.legal_consent_acceptances
    ADD CONSTRAINT legal_consent_acceptances_set_id_fkey FOREIGN KEY (set_id) REFERENCES public.legal_consent_sets(id);


--
-- Name: legal_consent_acceptances legal_consent_acceptances_user_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.legal_consent_acceptances
    ADD CONSTRAINT legal_consent_acceptances_user_id_fkey FOREIGN KEY (user_id) REFERENCES public.identity_users(id);


--
-- Name: legal_consent_set_items legal_consent_set_items_set_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.legal_consent_set_items
    ADD CONSTRAINT legal_consent_set_items_set_id_fkey FOREIGN KEY (set_id) REFERENCES public.legal_consent_sets(id);


--
-- Name: legal_consent_set_items legal_consent_set_items_slug_release_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.legal_consent_set_items
    ADD CONSTRAINT legal_consent_set_items_slug_release_id_fkey FOREIGN KEY (slug, release_id) REFERENCES public.legal_document_releases(slug, id);


--
-- Name: legal_document_drafts legal_document_drafts_slug_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.legal_document_drafts
    ADD CONSTRAINT legal_document_drafts_slug_fkey FOREIGN KEY (slug) REFERENCES public.legal_documents(slug);


--
-- Name: legal_document_drafts legal_document_drafts_updated_by_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.legal_document_drafts
    ADD CONSTRAINT legal_document_drafts_updated_by_fkey FOREIGN KEY (updated_by) REFERENCES public.identity_management_principals(id);


--
-- Name: legal_document_releases legal_document_releases_published_by_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.legal_document_releases
    ADD CONSTRAINT legal_document_releases_published_by_fkey FOREIGN KEY (published_by) REFERENCES public.identity_management_principals(id);


--
-- Name: legal_document_releases legal_document_releases_slug_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.legal_document_releases
    ADD CONSTRAINT legal_document_releases_slug_fkey FOREIGN KEY (slug) REFERENCES public.legal_documents(slug);


--
-- Name: legal_documents legal_documents_slug_current_release_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.legal_documents
    ADD CONSTRAINT legal_documents_slug_current_release_id_fkey FOREIGN KEY (slug, current_release_id) REFERENCES public.legal_document_releases(slug, id);


--
-- Name: legal_publications legal_publications_principal_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.legal_publications
    ADD CONSTRAINT legal_publications_principal_id_fkey FOREIGN KEY (principal_id) REFERENCES public.identity_management_principals(id);


--
-- Name: legal_release_pdfs legal_release_pdfs_release_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.legal_release_pdfs
    ADD CONSTRAINT legal_release_pdfs_release_id_fkey FOREIGN KEY (release_id) REFERENCES public.legal_document_releases(id);


--
-- Name: lottery_challenge_limits lottery_challenge_limits_user_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.lottery_challenge_limits
    ADD CONSTRAINT lottery_challenge_limits_user_id_fkey FOREIGN KEY (user_id) REFERENCES public.identity_users(id);


--
-- Name: lottery_challenges lottery_challenges_round_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.lottery_challenges
    ADD CONSTRAINT lottery_challenges_round_id_fkey FOREIGN KEY (round_id) REFERENCES public.lottery_rounds(id);


--
-- Name: lottery_challenges lottery_challenges_user_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.lottery_challenges
    ADD CONSTRAINT lottery_challenges_user_id_fkey FOREIGN KEY (user_id) REFERENCES public.identity_users(id);


--
-- Name: lottery_participants lottery_participants_round_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.lottery_participants
    ADD CONSTRAINT lottery_participants_round_id_fkey FOREIGN KEY (round_id) REFERENCES public.lottery_rounds(id);


--
-- Name: lottery_participants lottery_participants_tenant_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.lottery_participants
    ADD CONSTRAINT lottery_participants_tenant_id_fkey FOREIGN KEY (tenant_id) REFERENCES public.identity_tenants(id);


--
-- Name: lottery_participants lottery_participants_user_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.lottery_participants
    ADD CONSTRAINT lottery_participants_user_id_fkey FOREIGN KEY (user_id) REFERENCES public.identity_users(id);


--
-- Name: lottery_rounds lottery_rounds_created_by_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.lottery_rounds
    ADD CONSTRAINT lottery_rounds_created_by_fkey FOREIGN KEY (created_by) REFERENCES public.identity_management_principals(id);


--
-- Name: lottery_winners lottery_winners_round_id_user_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.lottery_winners
    ADD CONSTRAINT lottery_winners_round_id_user_id_fkey FOREIGN KEY (round_id, user_id) REFERENCES public.lottery_participants(round_id, user_id);


--
-- Name: lottery_winners lottery_winners_tenant_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.lottery_winners
    ADD CONSTRAINT lottery_winners_tenant_id_fkey FOREIGN KEY (tenant_id) REFERENCES public.identity_tenants(id);


--
-- Name: mail_campaigns mail_campaigns_created_by_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mail_campaigns
    ADD CONSTRAINT mail_campaigns_created_by_fkey FOREIGN KEY (created_by) REFERENCES public.identity_management_principals(id);


--
-- Name: mail_opt_outs mail_opt_outs_user_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mail_opt_outs
    ADD CONSTRAINT mail_opt_outs_user_id_fkey FOREIGN KEY (user_id) REFERENCES public.identity_users(id) ON DELETE CASCADE;


--
-- Name: model_key_audit_events model_key_audit_events_account_group_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.model_key_audit_events
    ADD CONSTRAINT model_key_audit_events_account_group_id_fkey FOREIGN KEY (account_group_id) REFERENCES public.account_groups(id) ON DELETE RESTRICT;


--
-- Name: model_key_audit_events model_key_audit_events_key_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.model_key_audit_events
    ADD CONSTRAINT model_key_audit_events_key_id_fkey FOREIGN KEY (key_id) REFERENCES public.client_api_keys(id) ON DELETE RESTRICT;


--
-- Name: model_key_audit_events model_key_audit_events_session_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.model_key_audit_events
    ADD CONSTRAINT model_key_audit_events_session_id_fkey FOREIGN KEY (session_id) REFERENCES public.identity_sessions(id) ON DELETE RESTRICT;


--
-- Name: model_key_audit_events model_key_audit_events_tenant_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.model_key_audit_events
    ADD CONSTRAINT model_key_audit_events_tenant_id_fkey FOREIGN KEY (tenant_id) REFERENCES public.identity_tenants(id) ON DELETE RESTRICT;


--
-- Name: model_key_audit_events model_key_audit_events_tenant_id_user_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.model_key_audit_events
    ADD CONSTRAINT model_key_audit_events_tenant_id_user_id_fkey FOREIGN KEY (tenant_id, user_id) REFERENCES public.identity_users(tenant_id, id) ON DELETE RESTRICT;


--
-- Name: model_key_command_receipts model_key_command_receipts_key_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.model_key_command_receipts
    ADD CONSTRAINT model_key_command_receipts_key_id_fkey FOREIGN KEY (key_id) REFERENCES public.client_api_keys(id) ON DELETE RESTRICT;


--
-- Name: model_key_command_receipts model_key_command_receipts_tenant_id_user_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.model_key_command_receipts
    ADD CONSTRAINT model_key_command_receipts_tenant_id_user_id_fkey FOREIGN KEY (tenant_id, user_id) REFERENCES public.identity_users(tenant_id, id) ON DELETE RESTRICT;


--
-- Name: model_key_group_grants model_key_group_grants_account_group_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.model_key_group_grants
    ADD CONSTRAINT model_key_group_grants_account_group_id_fkey FOREIGN KEY (account_group_id) REFERENCES public.account_groups(id) ON DELETE RESTRICT;


--
-- Name: model_key_group_grants model_key_group_grants_tenant_id_user_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.model_key_group_grants
    ADD CONSTRAINT model_key_group_grants_tenant_id_user_id_fkey FOREIGN KEY (tenant_id, user_id) REFERENCES public.identity_users(tenant_id, id) ON DELETE RESTRICT;


--
-- Name: model_key_migration_events model_key_migration_events_key_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.model_key_migration_events
    ADD CONSTRAINT model_key_migration_events_key_id_fkey FOREIGN KEY (key_id) REFERENCES public.client_api_keys(id) ON DELETE RESTRICT;


--
-- Name: model_request_leases model_request_leases_request_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.model_request_leases
    ADD CONSTRAINT model_request_leases_request_id_fkey FOREIGN KEY (request_id) REFERENCES public.model_requests(id) ON DELETE CASCADE;


--
-- Name: model_requests model_requests_owner_fk; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.model_requests
    ADD CONSTRAINT model_requests_owner_fk FOREIGN KEY (tenant_id, user_id) REFERENCES public.identity_users(tenant_id, id) ON DELETE RESTRICT;


--
-- Name: ops_events ops_events_request_fk; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.ops_events
    ADD CONSTRAINT ops_events_request_fk FOREIGN KEY (model_request_id) REFERENCES public.model_requests(id) ON UPDATE RESTRICT ON DELETE CASCADE;


--
-- Name: payment_orders payment_orders_subscription_id_tenant_id_user_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.payment_orders
    ADD CONSTRAINT payment_orders_subscription_id_tenant_id_user_id_fkey FOREIGN KEY (subscription_id, tenant_id, user_id) REFERENCES public.commerce_subscriptions(id, tenant_id, user_id);


--
-- Name: payment_orders payment_orders_tenant_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.payment_orders
    ADD CONSTRAINT payment_orders_tenant_id_fkey FOREIGN KEY (tenant_id) REFERENCES public.identity_tenants(id);


--
-- Name: payment_orders payment_orders_user_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.payment_orders
    ADD CONSTRAINT payment_orders_user_id_fkey FOREIGN KEY (user_id) REFERENCES public.identity_users(id);


--
-- Name: plugin_account_group_resources plugin_account_group_resources_group_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.plugin_account_group_resources
    ADD CONSTRAINT plugin_account_group_resources_group_id_fkey FOREIGN KEY (group_id) REFERENCES public.account_groups(id) ON DELETE CASCADE;


--
-- Name: plugin_account_group_resources plugin_account_group_resources_instance_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.plugin_account_group_resources
    ADD CONSTRAINT plugin_account_group_resources_instance_id_fkey FOREIGN KEY (instance_id) REFERENCES public.plugin_instances(id) ON DELETE CASCADE;


--
-- Name: plugin_artifact_credentials plugin_artifact_credentials_artifact_sha256_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.plugin_artifact_credentials
    ADD CONSTRAINT plugin_artifact_credentials_artifact_sha256_fkey FOREIGN KEY (artifact_sha256) REFERENCES public.plugin_artifacts(sha256) ON DELETE CASCADE;


--
-- Name: plugin_artifact_credentials plugin_artifact_credentials_credential_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.plugin_artifact_credentials
    ADD CONSTRAINT plugin_artifact_credentials_credential_id_fkey FOREIGN KEY (credential_id) REFERENCES public.plugin_source_credentials(id);


--
-- Name: plugin_artifact_platforms plugin_artifact_platforms_artifact_sha256_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.plugin_artifact_platforms
    ADD CONSTRAINT plugin_artifact_platforms_artifact_sha256_fkey FOREIGN KEY (artifact_sha256) REFERENCES public.plugin_artifacts(sha256) ON DELETE CASCADE;


--
-- Name: plugin_artifacts plugin_artifacts_outbound_proxy_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.plugin_artifacts
    ADD CONSTRAINT plugin_artifacts_outbound_proxy_id_fkey FOREIGN KEY (outbound_proxy_id) REFERENCES public.outbound_proxies(id) ON DELETE RESTRICT;


--
-- Name: plugin_artifacts plugin_artifacts_plugin_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.plugin_artifacts
    ADD CONSTRAINT plugin_artifacts_plugin_id_fkey FOREIGN KEY (plugin_id) REFERENCES public.plugin_update_sources(plugin_id);


--
-- Name: plugin_client_api_key_resources plugin_client_api_key_resources_instance_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.plugin_client_api_key_resources
    ADD CONSTRAINT plugin_client_api_key_resources_instance_id_fkey FOREIGN KEY (instance_id) REFERENCES public.plugin_instances(id) ON DELETE CASCADE;


--
-- Name: plugin_client_api_key_resources plugin_client_api_key_resources_key_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.plugin_client_api_key_resources
    ADD CONSTRAINT plugin_client_api_key_resources_key_id_fkey FOREIGN KEY (key_id) REFERENCES public.client_api_keys(id) ON DELETE CASCADE;


--
-- Name: plugin_instance_secrets plugin_instance_secrets_instance_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.plugin_instance_secrets
    ADD CONSTRAINT plugin_instance_secrets_instance_id_fkey FOREIGN KEY (instance_id) REFERENCES public.plugin_instances(id) ON DELETE CASCADE;


--
-- Name: plugin_instances plugin_instances_artifact_sha256_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.plugin_instances
    ADD CONSTRAINT plugin_instances_artifact_sha256_fkey FOREIGN KEY (artifact_sha256) REFERENCES public.plugin_artifacts(sha256);


--
-- Name: plugin_state_generations plugin_state_generations_artifact_sha256_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.plugin_state_generations
    ADD CONSTRAINT plugin_state_generations_artifact_sha256_fkey FOREIGN KEY (artifact_sha256) REFERENCES public.plugin_artifacts(sha256);


--
-- Name: plugin_state_generations plugin_state_generations_instance_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.plugin_state_generations
    ADD CONSTRAINT plugin_state_generations_instance_id_fkey FOREIGN KEY (instance_id) REFERENCES public.plugin_instances(id) ON DELETE CASCADE;


--
-- Name: plugin_state_generations plugin_state_generations_source_generation_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.plugin_state_generations
    ADD CONSTRAINT plugin_state_generations_source_generation_id_fkey FOREIGN KEY (source_generation_id) REFERENCES public.plugin_state_generations(id);


--
-- Name: plugin_state_records plugin_state_records_generation_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.plugin_state_records
    ADD CONSTRAINT plugin_state_records_generation_id_fkey FOREIGN KEY (generation_id) REFERENCES public.plugin_state_generations(id) ON DELETE CASCADE;


--
-- Name: plugin_update_sources plugin_update_sources_outbound_proxy_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.plugin_update_sources
    ADD CONSTRAINT plugin_update_sources_outbound_proxy_id_fkey FOREIGN KEY (outbound_proxy_id) REFERENCES public.outbound_proxies(id) ON DELETE RESTRICT;


--
-- Name: plugin_version_configurations plugin_version_configurations_artifact_sha256_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.plugin_version_configurations
    ADD CONSTRAINT plugin_version_configurations_artifact_sha256_fkey FOREIGN KEY (artifact_sha256) REFERENCES public.plugin_artifacts(sha256) ON DELETE CASCADE;


--
-- Name: plugin_version_configurations plugin_version_configurations_instance_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.plugin_version_configurations
    ADD CONSTRAINT plugin_version_configurations_instance_id_fkey FOREIGN KEY (instance_id) REFERENCES public.plugin_instances(id) ON DELETE CASCADE;


--
-- Name: provider_accounts provider_accounts_outbound_proxy_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.provider_accounts
    ADD CONSTRAINT provider_accounts_outbound_proxy_id_fkey FOREIGN KEY (outbound_proxy_id) REFERENCES public.outbound_proxies(id) ON DELETE RESTRICT;


--
-- Name: referral_accounts referral_accounts_user_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.referral_accounts
    ADD CONSTRAINT referral_accounts_user_id_fkey FOREIGN KEY (user_id) REFERENCES public.identity_users(id);


--
-- Name: referral_invitations referral_invitations_invitee_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.referral_invitations
    ADD CONSTRAINT referral_invitations_invitee_id_fkey FOREIGN KEY (invitee_id) REFERENCES public.identity_users(id);


--
-- Name: referral_invitations referral_invitations_inviter_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.referral_invitations
    ADD CONSTRAINT referral_invitations_inviter_id_fkey FOREIGN KEY (inviter_id) REFERENCES public.referral_accounts(user_id);


--
-- Name: referral_rebates referral_rebates_invitee_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.referral_rebates
    ADD CONSTRAINT referral_rebates_invitee_id_fkey FOREIGN KEY (invitee_id) REFERENCES public.identity_users(id);


--
-- Name: referral_rebates referral_rebates_inviter_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.referral_rebates
    ADD CONSTRAINT referral_rebates_inviter_id_fkey FOREIGN KEY (inviter_id) REFERENCES public.referral_accounts(user_id);


--
-- Name: referral_rebates referral_rebates_recharge_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.referral_rebates
    ADD CONSTRAINT referral_rebates_recharge_id_fkey FOREIGN KEY (recharge_id) REFERENCES public.confirmed_recharges(id);


--
-- Name: referral_transfers referral_transfers_tenant_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.referral_transfers
    ADD CONSTRAINT referral_transfers_tenant_id_fkey FOREIGN KEY (tenant_id) REFERENCES public.identity_tenants(id);


--
-- Name: referral_transfers referral_transfers_user_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.referral_transfers
    ADD CONSTRAINT referral_transfers_user_id_fkey FOREIGN KEY (user_id) REFERENCES public.identity_users(id);


--
-- Name: retail_billing_commands retail_billing_commands_operation_id_tenant_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.retail_billing_commands
    ADD CONSTRAINT retail_billing_commands_operation_id_tenant_id_fkey FOREIGN KEY (operation_id, tenant_id) REFERENCES public.billing_reservations(operation_id, tenant_id) ON DELETE RESTRICT;


--
-- Name: retail_price_book_revisions retail_price_book_revisions_created_by_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.retail_price_book_revisions
    ADD CONSTRAINT retail_price_book_revisions_created_by_fkey FOREIGN KEY (created_by) REFERENCES public.identity_management_principals(id) ON DELETE RESTRICT;


--
-- Name: retail_price_book_revisions retail_price_book_revisions_published_by_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.retail_price_book_revisions
    ADD CONSTRAINT retail_price_book_revisions_published_by_fkey FOREIGN KEY (published_by) REFERENCES public.identity_management_principals(id) ON DELETE RESTRICT;


--
-- Name: retail_price_catalog retail_price_catalog_published_revision_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.retail_price_catalog
    ADD CONSTRAINT retail_price_catalog_published_revision_id_fkey FOREIGN KEY (published_revision_id) REFERENCES public.retail_price_book_revisions(id) ON DELETE RESTRICT;


--
-- Name: retail_price_commands retail_price_commands_actor_principal_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.retail_price_commands
    ADD CONSTRAINT retail_price_commands_actor_principal_id_fkey FOREIGN KEY (actor_principal_id) REFERENCES public.identity_management_principals(id) ON DELETE RESTRICT;


--
-- Name: retail_price_commands retail_price_commands_revision_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.retail_price_commands
    ADD CONSTRAINT retail_price_commands_revision_id_fkey FOREIGN KEY (revision_id) REFERENCES public.retail_price_book_revisions(id) ON DELETE RESTRICT;


--
-- Name: retail_price_commands retail_price_commands_session_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.retail_price_commands
    ADD CONSTRAINT retail_price_commands_session_id_fkey FOREIGN KEY (session_id) REFERENCES public.identity_sessions(id) ON DELETE RESTRICT;


--
-- Name: retail_rate_cards retail_rate_cards_account_group_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.retail_rate_cards
    ADD CONSTRAINT retail_rate_cards_account_group_id_fkey FOREIGN KEY (account_group_id) REFERENCES public.account_groups(id) ON DELETE RESTRICT;


--
-- Name: retail_rate_cards retail_rate_cards_revision_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.retail_rate_cards
    ADD CONSTRAINT retail_rate_cards_revision_id_fkey FOREIGN KEY (revision_id) REFERENCES public.retail_price_book_revisions(id) ON DELETE RESTRICT;


--
-- Name: retail_rate_cards retail_rate_cards_revision_time_band_fk; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.retail_rate_cards
    ADD CONSTRAINT retail_rate_cards_revision_time_band_fk FOREIGN KEY (revision_id, time_band_id) REFERENCES public.retail_time_bands(revision_id, id) ON DELETE RESTRICT;


--
-- Name: retail_rates retail_rates_rate_card_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.retail_rates
    ADD CONSTRAINT retail_rates_rate_card_id_fkey FOREIGN KEY (rate_card_id) REFERENCES public.retail_rate_cards(id) ON DELETE RESTRICT;


--
-- Name: retail_time_bands retail_time_bands_revision_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.retail_time_bands
    ADD CONSTRAINT retail_time_bands_revision_id_fkey FOREIGN KEY (revision_id) REFERENCES public.retail_price_book_revisions(id) ON DELETE RESTRICT;


--
-- Name: wallet_credit_commands wallet_credit_commands_actor_principal_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.wallet_credit_commands
    ADD CONSTRAINT wallet_credit_commands_actor_principal_id_fkey FOREIGN KEY (actor_principal_id) REFERENCES public.identity_management_principals(id) ON DELETE RESTRICT;


--
-- Name: wallet_credit_commands wallet_credit_commands_session_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.wallet_credit_commands
    ADD CONSTRAINT wallet_credit_commands_session_id_fkey FOREIGN KEY (session_id) REFERENCES public.identity_sessions(id) ON DELETE RESTRICT;


--
-- Name: wallet_credit_commands wallet_credit_commands_tenant_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.wallet_credit_commands
    ADD CONSTRAINT wallet_credit_commands_tenant_id_fkey FOREIGN KEY (tenant_id) REFERENCES public.identity_tenants(id) ON DELETE RESTRICT;


--
-- Name: wallet_credit_grants wallet_credit_grants_command_fk; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.wallet_credit_grants
    ADD CONSTRAINT wallet_credit_grants_command_fk FOREIGN KEY (tenant_id, command_id) REFERENCES public.wallet_credit_commands(tenant_id, id) ON DELETE RESTRICT;


--
-- Name: wallet_credit_grants wallet_credit_grants_ledger_fk; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.wallet_credit_grants
    ADD CONSTRAINT wallet_credit_grants_ledger_fk FOREIGN KEY (tenant_id, ledger_entry_id) REFERENCES public.wallet_ledger_entries(tenant_id, id) ON DELETE RESTRICT;


--
-- Name: wallet_credit_grants wallet_credit_grants_tenant_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.wallet_credit_grants
    ADD CONSTRAINT wallet_credit_grants_tenant_id_fkey FOREIGN KEY (tenant_id) REFERENCES public.identity_tenants(id) ON DELETE RESTRICT;


--
-- Name: wallet_ledger_entries wallet_ledger_entries_operation_fk; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.wallet_ledger_entries
    ADD CONSTRAINT wallet_ledger_entries_operation_fk FOREIGN KEY (operation_id, tenant_id) REFERENCES public.billing_reservations(operation_id, tenant_id) ON DELETE RESTRICT;


--
-- Name: wallet_ledger_entries wallet_ledger_entries_related_fk; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.wallet_ledger_entries
    ADD CONSTRAINT wallet_ledger_entries_related_fk FOREIGN KEY (tenant_id, related_entry_id) REFERENCES public.wallet_ledger_entries(tenant_id, id) ON DELETE RESTRICT;


--
-- Name: wallet_ledger_entries wallet_ledger_entries_tenant_id_fkey; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.wallet_ledger_entries
    ADD CONSTRAINT wallet_ledger_entries_tenant_id_fkey FOREIGN KEY (tenant_id) REFERENCES public.identity_tenants(id) ON DELETE RESTRICT;


--
-- PostgreSQL database dump complete
--



-- Singleton seed rows required by a fresh installation.
SET search_path TO public;

INSERT INTO public.runtime_settings (id, updated_at) VALUES (1, now());
INSERT INTO public.backup_settings (id, storage_revision, schedule_enabled, retention_days, retention_count, schedule_timezone, updated_at)
VALUES (1, 1, false, 0, 0, 'Asia/Shanghai', now());
INSERT INTO public.request_analytics_build_state (singleton) VALUES (true);
INSERT INTO public.retail_price_catalog (singleton) VALUES (true);
INSERT INTO public.identity_security_mutex (id) VALUES (true);
INSERT INTO public.identity_registration_policy DEFAULT VALUES;
INSERT INTO public.site_settings (singleton) VALUES (true);
INSERT INTO public.authentication_security (singleton) VALUES (true);
INSERT INTO public.generated_image_storage (singleton) VALUES (true);
INSERT INTO public.system_log_config (singleton) VALUES (true);
INSERT INTO public.legal_catalog_state (singleton, pending_review) VALUES (true, false);
