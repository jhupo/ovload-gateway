update workspace_settings
set values = jsonb_set(values, '{audit}', (values->'audit')
        || case when jsonb_typeof(values #> '{audit,shared}') = 'object' then
            jsonb_build_object('shared',
                ((values #> '{audit,shared}') - array['retries', 'sampleRate', 'nonHitRetentionDays'])
                || case when jsonb_typeof(values #> '{audit,shared,endpoints}') = 'array' then
                    jsonb_build_object('endpoints', coalesce((
                        select jsonb_agg(
                            case when jsonb_typeof(node) = 'object' then
                                node - array['timeoutMs', 'stateCharLimit']
                            else node end
                            order by position
                        )
                        from jsonb_array_elements(values #> '{audit,shared,endpoints}')
                            with ordinality as endpoints(node, position)
                    ), '[]'::jsonb))
                else '{}'::jsonb end
            )
        else '{}'::jsonb end
        || case when jsonb_typeof(values #> '{audit,prompt}') = 'object' then
            jsonb_build_object('prompt', (values #> '{audit,prompt}') - 'blockStatus')
        else '{}'::jsonb end
        || case when jsonb_typeof(values #> '{audit,content}') = 'object' then
            jsonb_build_object('content', (values #> '{audit,content}') - array['blockStatus', 'maxOutputChars'])
        else '{}'::jsonb end
    ),
    revision = revision + 1,
    updated_at = clock_timestamp()
where kind = 'features'
    and jsonb_typeof(values) = 'object'
    and jsonb_typeof(values->'audit') = 'object';
