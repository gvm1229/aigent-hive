-- Hive knowledge copy in a Supabase project used for nothing else.
-- Sent as one request, so it installs completely or not at all. Safe to run again.
-- Only the project's secret key (service_role) may read, write or call anything here.

do $$
declare installed int;
begin
  if to_regclass('public.hive_state') is not null then
    select schema_version into installed from public.hive_state where singleton = 1;
    if installed > 1 then
      raise exception 'hive: this database needs a newer Hive';
    end if;
  end if;
end $$;

create table if not exists public.hive_state (
  singleton int primary key check (singleton = 1),
  schema_version int not null,
  min_client_schema int not null,
  last_version bigint not null
);
insert into public.hive_state (singleton, schema_version, min_client_schema, last_version)
  values (1, 1, 1, 0) on conflict (singleton) do nothing;

create table if not exists public.hive_items (
  path text primary key,
  collection_id text not null,
  content text not null,
  sha256 text not null,
  version bigint not null,
  deleted boolean not null default false,
  computer_id text not null
);
create unique index if not exists hive_items_version on public.hive_items (version);

alter table public.hive_state enable row level security;
alter table public.hive_items enable row level security;

create or replace function public.hive_probe() returns jsonb
language sql stable security invoker set search_path = '' as $$
  select jsonb_build_object(
    'schema_version', s.schema_version,
    'min_client_schema', s.min_client_schema,
    'last_version', s.last_version,
    'database_bytes', pg_catalog.pg_database_size(pg_catalog.current_database()))
  from public.hive_state s where s.singleton = 1
$$;

-- The locked state row makes numbers visible in rising order, so a reader never skips one.
create or replace function public.hive_push(items jsonb) returns jsonb
language plpgsql security invoker set search_path = '' as $$
declare
  item jsonb;
  current_version bigint;
  next_version bigint;
  result jsonb := '[]';
begin
  if jsonb_array_length(items) > 500 then
    raise exception 'hive: too many items';
  end if;
  select last_version into strict next_version
    from public.hive_state where singleton = 1 for update;
  for item in select value from jsonb_array_elements(items) with ordinality order by ordinality
  loop
    select version into current_version from public.hive_items where path = item->>'path';
    if coalesce(current_version, 0) is distinct from (item->>'base_version')::bigint then
      result := result || jsonb_build_object('path', item->>'path', 'status', 'conflict');
    else
      next_version := next_version + 1;
      insert into public.hive_items
        (path, collection_id, content, sha256, version, deleted, computer_id)
      values (item->>'path', item->>'collection_id', item->>'content', item->>'sha256',
        next_version, (item->>'deleted')::boolean, item->>'computer_id')
      on conflict (path) do update set collection_id = excluded.collection_id,
        content = excluded.content, sha256 = excluded.sha256, version = excluded.version,
        deleted = excluded.deleted, computer_id = excluded.computer_id;
      result := result || jsonb_build_object(
        'path', item->>'path', 'status', 'stored', 'version', next_version);
    end if;
  end loop;
  update public.hive_state set last_version = next_version where singleton = 1;
  return result;
end $$;

-- One page: at most 500 rows and about 8 MB of text, but always at least one row.
create or replace function public.hive_pull(since bigint) returns jsonb
language sql stable security invoker set search_path = '' as $$
  with page as (
    select path, collection_id, content, sha256, version, deleted
    from public.hive_items where version > since order by version limit 500
  ), sized as (
    select page.*, row_number() over (order by version) as position,
      sum(octet_length(content)) over (order by version) as total
    from page
  )
  select coalesce(jsonb_agg(jsonb_build_object('path', path, 'collection_id', collection_id,
    'content', content, 'sha256', sha256, 'version', version, 'deleted', deleted)
    order by version), '[]'::jsonb)
  from sized where position = 1 or total <= 8388608
$$;

revoke all on public.hive_state, public.hive_items from public, anon, authenticated;
revoke all on function public.hive_probe(), public.hive_push(jsonb), public.hive_pull(bigint)
  from public, anon, authenticated;
grant select, insert, update, delete on public.hive_state, public.hive_items to service_role;
grant execute on function public.hive_probe(), public.hive_push(jsonb), public.hive_pull(bigint)
  to service_role;

notify pgrst, 'reload schema';
