-- Sumi Chart の同期データの置き場。Supabase の SQL Editor に貼って、1回実行する(何度実行してもよい)。
-- 1人1行。ログインした本人だけが、自分の行を読み書きできる。

create table if not exists public.sumi_sync (
  user_id uuid primary key default auth.uid() references auth.users (id) on delete cascade,
  -- 書くたびに変わる印。前に読んだ印のままのときだけ書きかえる
  rev text not null check (rev ~ '^[0-9a-f]{16}$'),
  -- 圧縮した同期データ(アプリで合言葉を決めたときは、暗号化したもの)
  data text not null check (octet_length(data) <= 20971520),
  updated_at timestamptz not null default now()
);

alter table public.sumi_sync enable row level security;

revoke all on table public.sumi_sync from anon, authenticated;
grant select, insert, update, delete on table public.sumi_sync to authenticated;

drop policy if exists "sumi_sync: own row" on public.sumi_sync;
create policy "sumi_sync: own row" on public.sumi_sync
  for all to authenticated
  using ((select auth.uid()) = user_id)
  with check ((select auth.uid()) = user_id);

-- 作った表を、すぐ API から使えるようにする
notify pgrst, 'reload schema';
