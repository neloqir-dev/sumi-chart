//+------------------------------------------------------------------+
//| SumiBridge — MetaTrader 5 の足データを Sumi Chart に渡す          |
//|                                                                  |
//| 売買は一切しません。通信もしません。                              |
//| MT5 の MQL5/Files/SumiBridge フォルダにファイルを書き、            |
//| 同じ PC で動いている sumi-serve がそれを読みます。                 |
//|   want.txt  … sumi-serve が書く「いま欲しい銘柄・時間足」          |
//|   alive.txt … この EA が動いている印                              |
//|   out/*.msg … この EA が書く足・現在値・銘柄一覧                   |
//|                                                                  |
//| 使い方: どれか1つのチャートに置くだけ(1つで全銘柄を扱います)。     |
//| 古い足まで全部ほしいときは、ツール → オプション → チャート の        |
//| 「チャートの最大バー数」を Unlimited にして MT5 を再起動します。     |
//+------------------------------------------------------------------+
#property copyright "Sumi Chart"
#property version   "2.16"
#property description "Sumi Chart に足データを渡します。売買も通信もしません。"

input int InpChunk           = 5000; // 1つのファイルに入れる足の数
input int InpBackfillPerTick = 10;   // 1回(0.5秒)に送る「古い足」のかたまりの数

#define DIR "SumiBridge\\"

long     g_off          = 0;   // サーバー時刻 − UTC(秒)
datetime g_start        = 0;
int      g_seq          = 0;
string   g_last         = "";  // 最後に書いたファイルの名前
ulong    g_sent_ms      = 0;
datetime g_symbols_sent = 0;
bool     g_busy         = false;
ulong    g_note_ms      = 0;   // 最後に記録を書いた時(書きすぎないように)

void Note(const string what);

string   g_used[];               // 最近使った銘柄
ulong    g_used_ms[];            // その銘柄を最後に使った時

void Touch(const string sym)
  {
   int n = ArraySize(g_used);
   for(int i = 0; i < n; i++)
      if(g_used[i] == sym)
        {
         g_used_ms[i] = GetTickCount64();
         return;
        }
   ArrayResize(g_used, n + 1, 256);
   ArrayResize(g_used_ms, n + 1, 256);
   g_used[n]    = sym;
   g_used_ms[n] = GetTickCount64();
  }

bool RecentlyUsed(const string sym, const ulong within_ms)
  {
   for(int i = ArraySize(g_used) - 1; i >= 0; i--)
      if(g_used[i] == sym)
         return(GetTickCount64() - g_used_ms[i] < within_ms);
   return(false);
  }

bool OnSomeChart(const string sym)
  {
   for(long c = ChartFirst(); c >= 0; c = ChartNext(c))
      if(ChartSymbol(c) == sym)
         return(true);
   return(false);
  }

//+------------------------------------------------------------------+
//| 銘柄を気配値表示に入れる(入れないと足が届かない)。                  |
//| 気配値表示に入れられる数には上限があるので、いっぱいなら             |
//| しばらく使っていない銘柄を外してから入れ直す(チャートを開いている銘柄は外さない) |
//+------------------------------------------------------------------+
bool Ensure(const string sym)
  {
   Touch(sym);
   if((bool)SymbolInfoInteger(sym, SYMBOL_SELECT))
      return(true);
   ResetLastError();
   if(SymbolSelect(sym, true))
      return(true);
   int removed = 0;
   for(int i = SymbolsTotal(true) - 1; i >= 0 && removed < 50; i--)
     {
      string s = SymbolName(i, true);
      if(s == sym || s == _Symbol || RecentlyUsed(s, 120000) || OnSomeChart(s))
         continue;
      if(SymbolSelect(s, false))
         removed++;
     }
   ResetLastError();
   if(SymbolSelect(sym, true))
      return(true);
   Note("気配値表示に入れられません " + sym + "(表示中 " + IntegerToString(SymbolsTotal(true)) + " 銘柄、外せたのは " + IntegerToString(removed) + ")");
   return(false);
  }

//+------------------------------------------------------------------+
//| 足がまだ揃っていない銘柄は、待たずに MT5 へ取り寄せだけ頼む。        |
//| EA から CopyRates を呼ぶと、揃うまで20秒ほど止まってしまい、          |
//| その間ほかの銘柄を頼めない。指標(移動平均)を1つ作ると、MT5 が裏で  |
//| その銘柄の足を取り寄せ始めるので、揃ってから CopyRates を呼ぶ。      |
//| 取り寄せは何銘柄でも同時に進む                                     |
//+------------------------------------------------------------------+
string          g_kick[];
ENUM_TIMEFRAMES g_kick_tf[];
int             g_kick_h[];
ulong           g_kick_ms[];
#define KICK_MAX     24      // 同時に取り寄せを頼んでおく数
#define KICK_WAIT_MS 120000  // これだけ待っても揃わなければ、前のやり方(待つ)で取りに行く

void Unkick(const int i)
  {
   if(g_kick_h[i] != INVALID_HANDLE)
      IndicatorRelease(g_kick_h[i]);
   int n = ArraySize(g_kick) - 1;
   g_kick[i] = g_kick[n];
   g_kick_tf[i] = g_kick_tf[n];
   g_kick_h[i] = g_kick_h[n];
   g_kick_ms[i] = g_kick_ms[n];
   ArrayResize(g_kick, n);
   ArrayResize(g_kick_tf, n);
   ArrayResize(g_kick_h, n);
   ArrayResize(g_kick_ms, n);
  }

// CopyRates を呼んでも止まらない(または、もう十分待った)なら true
bool Ready(const string sym, const ENUM_TIMEFRAMES tf)
  {
   int k = -1;
   for(int i = ArraySize(g_kick) - 1; i >= 0; i--)
      if(g_kick[i] == sym && g_kick_tf[i] == tf)
         k = i;
   if((bool)SeriesInfoInteger(sym, tf, SERIES_SYNCHRONIZED))
     {
      if(k >= 0)
         Unkick(k);
      return(true);
     }
   if(k >= 0)
     {
      if(GetTickCount64() - g_kick_ms[k] < KICK_WAIT_MS)
         return(false);
      Unkick(k);
      return(true);
     }
   int n = ArraySize(g_kick);
   if(n >= KICK_MAX)
      return(false); // 空きができるまで次の回に
   ArrayResize(g_kick, n + 1);
   ArrayResize(g_kick_tf, n + 1);
   ArrayResize(g_kick_h, n + 1);
   ArrayResize(g_kick_ms, n + 1);
   g_kick[n]    = sym;
   g_kick_tf[n] = tf;
   g_kick_h[n]  = iMA(sym, tf, 1, 0, MODE_SMA, PRICE_CLOSE);
   g_kick_ms[n] = GetTickCount64();
   return(false);
  }

// うまくいかなかったときに、エキスパートのログへ1行書く(10秒に1回まで)
void Note(const string what)
  {
   if(GetTickCount64() - g_note_ms < 10000)
      return;
   g_note_ms = GetTickCount64();
   Print("SumiBridge: ", what, " (err ", GetLastError(), ")");
   ResetLastError();
  }

//+------------------------------------------------------------------+
int OnInit()
  {
   g_off   = ServerOffset();
   g_start = TimeLocal();
   FolderCreate("SumiBridge");
   FolderCreate("SumiBridge\\out");
   EventSetMillisecondTimer(500);
   Comment("SumiBridge: 起動しました");
   return(INIT_SUCCEEDED);
  }

void OnDeinit(const int reason)
  {
   EventKillTimer();
   for(int i = ArraySize(g_kick) - 1; i >= 0; i--)
      Unkick(i);
   FileDelete(DIR + "alive.txt");
   Comment("");
  }

void OnTick() {}

//+------------------------------------------------------------------+
//| 取引サーバーの時刻と UTC の差(30分単位に丸める)                   |
//+------------------------------------------------------------------+
long ServerOffset()
  {
   long d = (long)TimeTradeServer() - (long)TimeGMT();
   return((long)MathRound((double)d / 1800.0) * 1800);
  }

//+------------------------------------------------------------------+
//| 文字をそのまま(UTF-8)ファイルに書く                               |
//+------------------------------------------------------------------+
bool WriteText(const string name, const string text)
  {
   int h = FileOpen(name, FILE_WRITE | FILE_BIN);
   if(h == INVALID_HANDLE)
      return(false);
   uchar data[];
   int   n = StringToCharArray(text, data, 0, WHOLE_ARRAY, CP_UTF8);
   if(n > 1)
      FileWriteArray(h, data, 0, n - 1); // 終わりの 0 は書かない
   FileClose(h);
   return(true);
  }

bool ReadText(const string name, string &text)
  {
   int h = FileOpen(name, FILE_READ | FILE_BIN | FILE_SHARE_READ | FILE_SHARE_WRITE);
   if(h == INVALID_HANDLE)
      return(false);
   uchar data[];
   int   n = (int)FileSize(h);
   if(n > 0)
      n = (int)FileReadArray(h, data, 0, n);
   FileClose(h);
   text = (n > 0) ? CharArrayToString(data, 0, n, CP_UTF8) : "";
   return(true);
  }

//+------------------------------------------------------------------+
//| sumi-serve に渡すファイルを1つ書く。1行目が種類、2行目からが中身   |
//| 書きかけを読まれないよう、別の名前で書いてから移す                 |
//+------------------------------------------------------------------+
bool Emit(const string header, const string body)
  {
   g_seq++;
   string name = StringFormat("%010d_%08d", (int)g_start, g_seq);
   string tmp  = DIR + "tmp_" + name + ".txt";
   if(!WriteText(tmp, header + "\n" + body))
      return(false);
   if(!FileMove(tmp, 0, DIR + "out\\" + name + ".msg", FILE_REWRITE))
     {
      FileDelete(tmp);
      return(false);
     }
   g_last    = name;
   g_sent_ms = GetTickCount64();
   return(true);
  }

//+------------------------------------------------------------------+
bool TfOf(const string s, ENUM_TIMEFRAMES &tf)
  {
   if(s == "M1")  { tf = PERIOD_M1;  return(true); }
   if(s == "M3")  { tf = PERIOD_M3;  return(true); }
   if(s == "M5")  { tf = PERIOD_M5;  return(true); }
   if(s == "M15") { tf = PERIOD_M15; return(true); }
   if(s == "M30") { tf = PERIOD_M30; return(true); }
   if(s == "H1")  { tf = PERIOD_H1;  return(true); }
   if(s == "H2")  { tf = PERIOD_H2;  return(true); }
   if(s == "H4")  { tf = PERIOD_H4;  return(true); }
   if(s == "D1")  { tf = PERIOD_D1;  return(true); }
   if(s == "W1")  { tf = PERIOD_W1;  return(true); }
   if(s == "MN1") { tf = PERIOD_MN1; return(true); }
   return(false);
  }

//+------------------------------------------------------------------+
//| 足を渡す(今の時差を引いた秒)。done=true は「これより古い足は無い」   |
//| 夏と冬で時差が変わる分は、引いた時差を見て sumi-serve が足ごとに直す |
//+------------------------------------------------------------------+
bool SendRates(const string sym, const string tfname, MqlRates &r[], const int from, const int count, const bool done)
  {
   int    digits = (int)SymbolInfoInteger(sym, SYMBOL_DIGITS);
   string body   = "";
   for(int i = from; i < from + count; i++)
     {
      long   t = (long)r[i].time - g_off;
      double v = (r[i].real_volume > 0) ? (double)r[i].real_volume : (double)r[i].tick_volume;
      StringAdd(body, IntegerToString(t) + "," + DoubleToString(r[i].open, digits) + "," + DoubleToString(r[i].high, digits) + "," +
                DoubleToString(r[i].low, digits) + "," + DoubleToString(r[i].close, digits) + "," + DoubleToString(v, 0) + "\n");
     }
   return(Emit("push\t" + sym + "\t" + tfname + "\t" + (done ? "1" : "0") + "\t" + IntegerToString(g_off), body));
  }

bool SendAll(const string sym, const string tfname, MqlRates &r[], const int n)
  {
   for(int from = 0; from < n; from += InpChunk)
     {
      if(!SendRates(sym, tfname, r, from, MathMin(InpChunk, n - from), false))
         return(false);
     }
   return(true);
  }

//+------------------------------------------------------------------+
//| MT5 が持っている一番古い足より前を見ているか(業者からの取り寄せも済んでいるときだけ true) |
//+------------------------------------------------------------------+
bool BeforeFirst(const string sym, const ENUM_TIMEFRAMES tf, const long to_server)
  {
   if(!(bool)SeriesInfoInteger(sym, tf, SERIES_SYNCHRONIZED))
      return(false);
   long first  = (long)SeriesInfoInteger(sym, tf, SERIES_FIRSTDATE);
   long term   = (long)SeriesInfoInteger(sym, tf, SERIES_TERMINAL_FIRSTDATE);
   long server = (long)SeriesInfoInteger(sym, tf, SERIES_SERVER_FIRSTDATE);
   if(first <= 0)
      return(false);
   // 業者側にもっと古い分があるのに、まだ手元に来ていないなら待つ
   if(server > 0 && term > server)
      return(false);
   return(to_server < first);
  }

//+------------------------------------------------------------------+
//| 日足・週足・月足は、MT5 が全期間の履歴を取り終えるまで何も返さない。 |
//| MT5 は新しい年から取ってくるので、1時間足なら数秒で出る。            |
//| それをまとめて仮の足を作り、先にチャートに出す(同じ1分足から作るので |
//| 値は本物と同じ)。揃ったら、続きの古い足を本物から渡す               |
//+------------------------------------------------------------------+
datetime Bucket(const datetime t, const ENUM_TIMEFRAMES tf)
  {
   datetime d = t - t % 86400;
   if(tf == PERIOD_D1)
      return(d);
   MqlDateTime m;
   TimeToStruct(d, m);
   if(tf == PERIOD_W1)
      return(d - m.day_of_week * 86400); // MT5 の週足は日曜から
   m.day = 1;
   return(StructToTime(m));
  }

// 仮の足を渡せたら true。1時間足がまだ少ないうちは何もしない(待たない)
bool Provisional(const string sym, const ENUM_TIMEFRAMES tf, const string tfname)
  {
   long have = SeriesInfoInteger(sym, PERIOD_H1, SERIES_BARS_COUNT);
   // 少なすぎると数週ぶんしか出ないので、1かたまり(約10か月ぶん)たまるまで待つ。数秒でたまる
   if(have < InpChunk)
     {
      Ready(sym, PERIOD_H1); // 1時間足の取り寄せを頼んでおく
      return(false);
     }
   MqlRates h[];
   int n = CopyRates(sym, PERIOD_H1, 0, (int)MathMin(have, (long)InpChunk), h);
   if(n <= 0)
      return(false);
   MqlRates out[];
   int m = 0;
   for(int i = 0; i < n; i++)
     {
      datetime b = Bucket(h[i].time, tf);
      if(m == 0 || out[m - 1].time != b)
        {
         ArrayResize(out, m + 1, 512);
         out[m] = h[i];
         out[m].time = b;
         m++;
         continue;
        }
      out[m - 1].high = MathMax(out[m - 1].high, h[i].high);
      out[m - 1].low  = MathMin(out[m - 1].low, h[i].low);
      out[m - 1].close = h[i].close;
      out[m - 1].tick_volume += h[i].tick_volume;
      out[m - 1].real_volume += h[i].real_volume;
      out[m - 1].spread = h[i].spread;
     }
   // 一番古いまとまりは途中から始まっているかもしれないので外す(1時間足が全期間あるときは残す)
   int from = (n >= InpChunk && m > 1) ? 1 : 0;
   if(m - from <= 0)
      return(false);
   return(SendRates(sym, tfname, out, from, m - from, false));
  }

//+------------------------------------------------------------------+
//| 1つの銘柄・時間足について、足りない分を渡す                        |
//|  last / first : sumi-serve が持っている最新・最古の足(UTC秒、0 は無し) |
//+------------------------------------------------------------------+
void Serve(const string sym, const string tfname, const long last, const long first, const bool complete, const int budget)
  {
   ENUM_TIMEFRAMES tf;
   if(!TfOf(tfname, tf))
      return;
   if(!Ensure(sym))
      return;
   // 日足より長い足をまだ何も渡していなければ、1時間足から仮の足を作って先に出す。
   // (MT5 は「揃った」と言いながら、全期間を取り終えるまで日足・週足・月足を返さないことがある)
   if(last == 0 && (tf == PERIOD_D1 || tf == PERIOD_W1 || tf == PERIOD_MN1) && Provisional(sym, tf, tfname))
      return;
   if(!Ready(sym, tf))
      return; // 裏で取り寄せ中。揃ったら次の回に渡す
   MqlRates r[];
   if(last == 0)
     {
      // まだ何も無い。まず最新のかたまりを渡す(古い分は次から)
      int n0 = CopyRates(sym, tf, 0, InpChunk, r);
      if(n0 <= 0)
         Note("足がまだありません " + sym + " " + tfname);
      if(n0 > 0)
         SendRates(sym, tfname, r, 0, n0, n0 < InpChunk && BeforeFirst(sym, tf, (long)r[0].time - 1));
      return;
     }
   // 最新の足(作りかけの足も毎回渡し直す)
   int n = CopyRates(sym, tf, (datetime)(last + g_off), (datetime)(TimeTradeServer() + 7 * 86400), r);
   if(n > 0)
      SendAll(sym, tfname, r, n);
   if(complete || first == 0)
      return;
   // 古い足を、さかのぼりながら渡す
   long oldest = first;
   for(int c = 0; c < budget; c++)
     {
      long to = oldest + g_off - 1;
      if(to <= 0)
         break;
      int m = CopyRates(sym, tf, (datetime)to, InpChunk, r);
      if(m <= 0)
        {
         // 一番古い足より前を頼んだときも 0 か −1 が返る。それなら「これより古い足は無い」と伝える
         if(BeforeFirst(sym, tf, to))
            SendRates(sym, tfname, r, 0, 0, true);
         break; // そうでなければ業者からの取り寄せ中。次の回にもう一度
        }
      bool end = m < InpChunk && BeforeFirst(sym, tf, (long)r[0].time - 1);
      if(!SendRates(sym, tfname, r, 0, m, end))
         break;
      oldest = (long)r[0].time - g_off;
      if(end)
         break;
     }
  }

//+------------------------------------------------------------------+
//| 現在値と前日の終値                                               |
//+------------------------------------------------------------------+
string Quote(const string sym)
  {
   if(!Ensure(sym))
      return("");
   double last = SymbolInfoDouble(sym, SYMBOL_BID);
   if(last <= 0)
      last = SymbolInfoDouble(sym, SYMBOL_LAST);
   double prev = iClose(sym, PERIOD_D1, 1);
   if(last <= 0)
      return("");
   int digits = (int)SymbolInfoInteger(sym, SYMBOL_DIGITS);
   return(sym + "\t" + DoubleToString(last, digits) + "\t" + DoubleToString(prev, digits) + "\n");
  }

string Clean(string s)
  {
   StringReplace(s, "\t", " ");
   StringReplace(s, "\r", " ");
   StringReplace(s, "\n", " ");
   return(s);
  }

//+------------------------------------------------------------------+
//| MT5 にある全銘柄(名前・説明・分類)を渡す                          |
//+------------------------------------------------------------------+
void SendSymbols()
  {
   int    total = SymbolsTotal(false);
   string body  = "";
   for(int i = 0; i < total; i++)
     {
      string name = SymbolName(i, false);
      if(name == "")
         continue;
      StringAdd(body, name + "\t" + Clean(SymbolInfoString(name, SYMBOL_DESCRIPTION)) + "\t" + Clean(SymbolInfoString(name, SYMBOL_PATH)) + "\n");
     }
   if(body != "" && Emit("symbols", body))
      g_symbols_sent = TimeLocal();
  }

//+------------------------------------------------------------------+
//| 0.5秒ごと: Sumi Chart が欲しがっているものを読んで、渡す           |
//|   A <最後に取り込んだファイル名> <sumi-serve の時刻(UTC秒)>        |
//|   B <銘柄> <時間足> <最新の時刻> <最古の時刻> <最古まで済みなら1> [古い足のかたまりの数] |
//|   Q <銘柄>                                                       |
//+------------------------------------------------------------------+
void OnTimer()
  {
   if(g_busy)
      return;
   g_busy = true;
   WriteText(DIR + "alive.txt", IntegerToString((long)TimeGMT()));
   string want;
   if(!ReadText(DIR + "want.txt", want))
     {
      Comment("SumiBridge: sumi-serve を待っています(Sumi Chart を開いてください)");
      g_busy = false;
      return;
     }
   string lines[];
   int    n = StringSplit(want, '\n', lines);
   // 1行目で、sumi-serve が動いているか・こちらの書いた分を取り込み終えたかを見る
   string a[];
   if(n < 1 || StringSplit(lines[0], '\t', a) < 3 || a[0] != "A" || MathAbs((long)TimeGMT() - StringToInteger(a[2])) > 6)
     {
      Comment("SumiBridge: sumi-serve を待っています(Sumi Chart を開いてください)");
      g_busy = false;
      return;
     }
   if(g_last != "" && a[1] != g_last && GetTickCount64() - g_sent_ms < 5000)
     {
      g_busy = false; // まだ取り込み中。同じものを二重に書かない
      return;
     }
   g_off = ServerOffset();
   // sumi-serve が起動し直したとき(取り込み済みの名前が空)と、5分ごとに、銘柄一覧を渡す
   if(a[1] == "" || TimeLocal() - g_symbols_sent > 300)
      SendSymbols();
   string quotes = "";
   int    series = 0;
   for(int i = 1; i < n; i++)
     {
      string p[];
      int    k = StringSplit(lines[i], '\t', p);
      if(k >= 2 && p[0] == "Q")
         StringAdd(quotes, Quote(p[1]));
      else if(k >= 6 && p[0] == "B")
        {
         // 7つ目があれば、古い足を送るかたまりの数(裏での取り寄せは少なめ)
         int budget = (k >= 7) ? (int)StringToInteger(p[6]) : InpBackfillPerTick;
         Serve(p[1], p[2], StringToInteger(p[3]), StringToInteger(p[4]), StringToInteger(p[5]) == 1, MathMax(budget, 1));
         series++;
        }
     }
   if(quotes != "")
      Emit("quotes", quotes);
   Comment("SumiBridge: Sumi Chart とつながっています(表示中のチャート ", series, " 個)");
   g_busy = false;
  }
//+------------------------------------------------------------------+
