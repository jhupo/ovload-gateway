-- Simplify account scheduling to smart-only, move scheduled quality probe
-- settings into channel monitoring, remove per-account quality schedule
-- overrides, and add per-account API retry policy persistence.

update workspace_settings
set values = jsonb_set(
  values,
  '{monitoring,qualityProbe}',
  coalesce(
    (
      select jsonb_build_object(
        'enabled', coalesce((quality_probe_json ->> 'enabled')::boolean, false),
        'intervalHours', greatest(1, least(168, coalesce((quality_probe_json ->> 'intervalHours')::int, 12)))
      )
      from runtime_settings
      where id = 1
    ),
    '{"enabled":false,"intervalHours":12}'::jsonb
  ),
  true
)
where kind = 'pages'
  and values ? 'monitoring'
  and not ((values -> 'monitoring') ? 'qualityProbe');

update provider_accounts
set quality_status_json = quality_status_json - 'scheduleOverride'
where quality_status_json is not null
  and quality_status_json ? 'scheduleOverride';

update runtime_settings
set smart_scheduling_json = smart_scheduling_json - 'retryableHttpStatuses'
where id = 1
  and smart_scheduling_json ? 'retryableHttpStatuses';

alter table runtime_settings
  drop column rotation_strategy,
  drop column quality_probe_json;

alter table provider_accounts
  add column api_retry_policy_json jsonb;
