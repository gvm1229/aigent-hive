
-- Supabase: only the project's secret key (service_role) may read, write or call anything here.
-- Functions run with the caller's rights.
alter table public.hive_state enable row level security;
alter table public.hive_items enable row level security;
revoke all on public.hive_state, public.hive_items from anon, authenticated;
revoke all on function public.hive_probe(), public.hive_push(jsonb), public.hive_pull(bigint)
  from anon, authenticated;
grant select, insert, update, delete on public.hive_state, public.hive_items to service_role;
grant execute on function public.hive_probe(), public.hive_push(jsonb), public.hive_pull(bigint)
  to service_role;

notify pgrst, 'reload schema';
