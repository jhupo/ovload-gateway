-- Published texts and their acceptance evidence have independent revisions.
create table legal_documents (
    slug text primary key check(length(slug) <= 80 and slug ~ '^[a-z0-9]+(-[a-z0-9]+)*$'),
    category text not null check(length(category) between 1 and 80),
    position integer not null check(position between 0 and 1000),
    current_release_id uuid
);
create sequence legal_draft_revision start 2;
create table legal_document_drafts (
    slug text primary key references legal_documents(slug),
    revision bigint not null check(revision > 0),
    content jsonb not null,
    updated_by uuid references identity_management_principals(id),
    updated_at timestamptz not null default clock_timestamp()
);
create table legal_document_releases (
    id uuid primary key,
    slug text not null references legal_documents(slug),
    category text not null,
    version text not null,
    content jsonb not null,
    content_sha256 bytea not null check(octet_length(content_sha256)=32),
    search_text jsonb not null,
    published_by uuid not null references identity_management_principals(id),
    published_xid xid8 not null default pg_current_xact_id(),
    published_at timestamptz not null default transaction_timestamp(),
    effective_at timestamptz not null default transaction_timestamp(),
    unique(slug, version),
    unique(slug, id)
);
alter table legal_documents add foreign key (slug, current_release_id)
    references legal_document_releases(slug, id);
create index legal_release_history on legal_document_releases (slug, published_at desc, id desc);
create table legal_release_pdfs (
    release_id uuid not null references legal_document_releases(id),
    locale text not null check(locale in ('zh','en')),
    pdf_bytes bytea not null check(octet_length(pdf_bytes) between 1 and 5242880),
    sha256 bytea not null check(octet_length(sha256)=32),
    primary key(release_id, locale)
);
create table legal_consent_sets (
    id uuid primary key,
    published_xid xid8 not null default pg_current_xact_id(),
    created_at timestamptz not null default transaction_timestamp()
);
create table legal_consent_set_items (
    set_id uuid not null references legal_consent_sets(id),
    position integer not null check(position between 0 and 9),
    slug text not null,
    release_id uuid not null,
    primary key(set_id, position),
    unique(set_id, slug),
    foreign key(slug, release_id) references legal_document_releases(slug, id)
);
create table legal_catalog_state (
    singleton boolean primary key default true check(singleton),
    revision bigint not null default 1 check(revision > 0),
    consent_set_id uuid references legal_consent_sets(id),
    pending_review boolean not null default false
);
insert into legal_catalog_state (pending_review)
select agreement->>'enabled' = 'true' from identity_registration_policy where singleton;
-- A previously active agreement requires operator approval of the first bilingual publication.
-- Archive the original settings and retain both 0050 history tables and their foreign keys.
create table legal_prior_agreement (document jsonb not null, revision bigint primary key);
insert into legal_prior_agreement (document, revision)
select agreement, revision from identity_registration_policy where singleton;
insert into legal_documents (slug, category, position)
select doc->>'slug',
    case doc->>'slug' when 'terms' then 'terms'
        when 'usage-policy' then 'usage-policy'
        when 'supported-regions' then 'supported-regions'
        else 'service-specific' end,
    ordinality - 1
from legal_prior_agreement,
     jsonb_array_elements(document->'documents') with ordinality as entries(doc, ordinality)
where doc->>'slug' ~ '^[a-z0-9]+(-[a-z0-9]+)*$';
insert into legal_document_drafts (slug, revision, content)
select d.slug, 1, jsonb_build_object(
    'version', '1.0', 'category', d.category, 'position', d.position, 'titles', jsonb_build_object('zh', doc->>'title', 'en', ''),
    'sections', jsonb_build_array(jsonb_build_object(
        'id', 'overview', 'level', 2,
        'titles', jsonb_build_object('zh', doc->>'title', 'en', ''),
        'markdown', jsonb_build_object('zh', doc->>'content', 'en', '')
    ))
)
from legal_prior_agreement, jsonb_array_elements(document->'documents') as entries(doc)
join legal_documents d on d.slug=doc->>'slug';
alter table identity_registration_policy drop column agreement;

-- Short-lived old attempts carry a different consent contract. Preserve challenge evidence.
update identity_notification_outbox n set state='cancelled'
from identity_lifecycle_challenges c
where n.challenge_id=c.id and n.state='pending' and c.purpose='registration';
update identity_lifecycle_challenges set consumed_at=clock_timestamp()
where purpose='registration' and consumed_at is null;
delete from identity_oauth_attempts;

create table legal_publications (
    id uuid primary key,
    principal_id uuid not null references identity_management_principals(id),
    idempotency_key text not null,
    expected_revision bigint not null check(expected_revision > 0),
    request jsonb not null,
    frozen_drafts jsonb not null,
    status text not null default 'pending' check(status in ('pending','rendering','published','failed')),
    error text,
    lease_id uuid,
    lease_until timestamptz,
    attempts integer not null default 0 check(attempts between 0 and 3),
    created_at timestamptz not null default clock_timestamp(),
    unique(principal_id, idempotency_key)
);
create index legal_publication_queue on legal_publications (created_at, id)
where status in ('pending', 'rendering');

create table legal_consent_acceptances (
    attempt_id uuid primary key,
    user_id uuid not null references identity_users(id),
    set_id uuid not null references legal_consent_sets(id),
    locale text not null check(locale in ('zh','en')),
    channel text not null check(channel in ('login','registration','oauth')),
    accepted_at timestamptz not null default clock_timestamp()
);
create index legal_prior_acceptance_history on identity_agreement_acceptances (accepted_at desc, id desc);
create index legal_consent_acceptance_history on legal_consent_acceptances (accepted_at desc, attempt_id desc);

create trigger legal_prior_agreement_immutable before update or delete on legal_prior_agreement
for each row execute function reject_identity_consent_mutation();
create trigger legal_release_immutable before update or delete on legal_document_releases
for each row execute function reject_identity_consent_mutation();
create trigger legal_pdf_immutable before update or delete on legal_release_pdfs
for each row execute function reject_identity_consent_mutation();
create trigger legal_consent_set_immutable before update or delete on legal_consent_sets
for each row execute function reject_identity_consent_mutation();
create trigger legal_consent_membership_immutable before update or delete on legal_consent_set_items
for each row execute function reject_identity_consent_mutation();
create trigger legal_consent_acceptance_immutable before update or delete on legal_consent_acceptances
for each row execute function reject_identity_consent_mutation();

-- Every release pair and every consent membership must be complete before becoming visible.
create function check_legal_pdf_publication() returns trigger language plpgsql as $$
begin
    if not exists (
        select 1 from legal_document_releases r
        where r.id=new.release_id and r.published_xid=pg_current_xact_id()
    ) then raise exception 'legal PDFs must be written during release publication'; end if;
    return new;
end $$;
create trigger legal_pdf_same_publication before insert on legal_release_pdfs
for each row execute function check_legal_pdf_publication();

create function check_legal_release_artifacts() returns trigger language plpgsql as $$
begin
    if (select count(*) from legal_release_pdfs where release_id=new.id) <> 2 then
        raise exception 'legal releases require both language PDFs';
    end if;
    return new;
end $$;
create constraint trigger legal_release_requires_pdfs after insert on legal_document_releases
deferrable initially deferred for each row execute function check_legal_release_artifacts();

create function check_legal_set_membership_publication() returns trigger language plpgsql as $$
begin
    if not exists (
        select 1 from legal_consent_sets s join legal_documents d on d.slug=new.slug
        where s.id=new.set_id and s.published_xid=pg_current_xact_id()
        and d.current_release_id=new.release_id
    ) then raise exception 'legal consent requires a current release in the creation transaction'; end if;
    return new;
end $$;
create trigger legal_consent_same_publication before insert on legal_consent_set_items
for each row execute function check_legal_set_membership_publication();

create function check_legal_set_membership() returns trigger language plpgsql as $$
begin
    if not exists (select 1 from legal_consent_set_items where set_id=new.id) then
        raise exception 'legal consent sets must contain a release';
    end if;
    return new;
end $$;
create constraint trigger legal_set_requires_membership after insert on legal_consent_sets
deferrable initially deferred for each row execute function check_legal_set_membership();
