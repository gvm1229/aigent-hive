
-- Supabase: only the project's secret key (service_role) may read, write or call anything here.
-- Functions run with the caller's rights.
alter table public.hive_state enable row level security;
alter table public.hive_items enable row level security;
alter table public.hive_computers enable row level security;
revoke all on public.hive_state, public.hive_items, public.hive_computers
  from anon, authenticated;
revoke all on function public.hive_probe(), public.hive_push(jsonb), public.hive_pull(bigint),
  public.hive_survey(), public.hive_seen(text, text, text), public.hive_forget(text)
  from anon, authenticated;
grant select, insert, update, delete on public.hive_state, public.hive_items,
  public.hive_computers to service_role;
grant execute on function public.hive_probe(), public.hive_push(jsonb), public.hive_pull(bigint),
  public.hive_survey(), public.hive_seen(text, text, text), public.hive_forget(text)
  to service_role;

notify pgrst, 'reload schema';
