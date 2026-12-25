-- Hive knowledge copy: tables and functions every Postgres provider shares.
-- One provider file with the rights follows it in the same request, so everything installs
-- completely or not at all. Safe to run again.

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

-- The computers that use this copy. `os` and `number` make the name people see, such as
-- "Windows computer 1"; the real name of a computer never comes here.
alter table public.hive_state add column if not exists computers int not null default 0;
create table if not exists public.hive_computers (
  computer_id text primary key check (computer_id ~ '^[a-z0-9]{8,40}$'),
  os text not null check (os in ('windows', 'macos', 'linux', 'other')),
  number int not null,
  last_sync_on text not null check (last_sync_on ~ '^[0-9]{4}-[0-9]{2}-[0-9]{2}$')
);

create or replace function public.hive_probe() returns jsonb
language sql stable set search_path = pg_catalog, pg_temp as $$
  select jsonb_build_object(
    'schema_version', s.schema_version,
    'min_client_schema', s.min_client_schema,
    'last_version', s.last_version,
    'database_bytes', pg_catalog.pg_database_size(pg_catalog.current_database()))
  from public.hive_state s where s.singleton = 1
$$;

-- The locked state row makes numbers visible in rising order, so a reader never skips one.
create or replace function public.hive_push(items jsonb) returns jsonb
language plpgsql set search_path = pg_catalog, pg_temp as $$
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
language sql stable set search_path = pg_catalog, pg_temp as $$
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

-- What a person needs to recognize this copy among several.
create or replace function public.hive_survey() returns jsonb
language sql stable set search_path = pg_catalog, pg_temp as $$
  select jsonb_build_object(
    'knowledge', (select count(*) from public.hive_items
      where not deleted and (path like '%/Claims/%' or path like '%/Wiki/%')),
    'last_sync_on', (select max(last_sync_on) from public.hive_computers))
$$;

-- Note the sync of one computer and answer with all of them. A new computer gets the next
-- number, and a number is never used again.
create or replace function public.hive_seen(computer text, system text, day text) returns jsonb
language plpgsql set search_path = pg_catalog, pg_temp as $$
declare
  next_number int;
begin
  update public.hive_computers set os = system, last_sync_on = day where computer_id = computer;
  if not found then
    update public.hive_state set computers = computers + 1 where singleton = 1
      returning computers into strict next_number;
    insert into public.hive_computers (computer_id, os, number, last_sync_on)
      values (computer, system, next_number, day);
  end if;
  return (select jsonb_agg(jsonb_build_object('computer_id', c.computer_id, 'os', c.os,
    'number', c.number, 'last_sync_on', c.last_sync_on) order by c.number)
    from public.hive_computers c);
end $$;

-- Take one computer off the list. Its access ends separately; see the provider files.
create or replace function public.hive_forget(computer text) returns jsonb
language sql set search_path = pg_catalog, pg_temp as $$
  delete from public.hive_computers where computer_id = computer;
  select 'true'::jsonb
$$;

revoke all on public.hive_state, public.hive_items, public.hive_computers from public;
revoke all on function public.hive_probe(), public.hive_push(jsonb), public.hive_pull(bigint),
  public.hive_survey(), public.hive_seen(text, text, text), public.hive_forget(text)
  from public;
