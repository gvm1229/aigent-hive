
-- Neon: every computer signs in with its own role, a member of hive_sync. That group may call
-- the functions below and nothing else; they run with the rights of the table owner. Only the
-- owner takes a computer off the list, together with its role.
do $$
begin
  if not exists (select from pg_catalog.pg_roles where rolname = 'hive_sync') then
    create role hive_sync nologin;
  end if;
end $$;
alter function public.hive_probe() security definer;
alter function public.hive_push(jsonb) security definer;
alter function public.hive_pull(bigint) security definer;
alter function public.hive_seen(text, text, text) security definer;
revoke create on schema public from public;
grant usage on schema public to hive_sync;
grant execute on function public.hive_probe(), public.hive_push(jsonb), public.hive_pull(bigint),
  public.hive_seen(text, text, text) to hive_sync;
