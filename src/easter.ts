// Little easter eggs that run entirely in the widget (no Claude, no quota).
//
// - Spin the cursor around her head a few times → she gets dizzy (white swirl eyes, wobbling
//   head) and complains, with her voice.
// - The later it gets, the sleepier she looks; deep in the night she nods off now and then.
import type { Say } from "./brain";

/** A ready-made line: English and Indonesian subtitles, one Japanese voice line for both. */
export interface Line extends Say {
  id: string;
}

/** Subtitle language of her ready-made lines (Settings → Claude → Conversation language). */
export type SubtitleLang = "en" | "id";

/** The line as she says it: the subtitle in `lang`, the same Japanese voice (and voice cache). */
export function localize(line: Line, lang: SubtitleLang): Say {
  return { en: lang === "id" ? line.id : line.en, jp: line.jp };
}

// ---------------------------------------------------------------- dizzy

/** Net turns around her head, in one direction, within the window below. */
const SPIN_TURNS = 2.5;
const SPIN_WINDOW_MS = 3000;
/** Ring around her eyes that counts as "around her head" (× her look radius). */
const RING_MIN = 0.1;
const RING_MAX = 1.0;
/** A sample that jumps further than this (radians) is the cursor leaving, not circling. */
const MAX_STEP = 1.2;
const COOLDOWN_MS = 25_000;

export const DIZZY_LINES: Line[] = [
  { en: "W-whoa… everything is spinning…", id: "W-waduh… semuanya muter-muter…", jp: "わ、わわ…目が回ります…" },
  { en: "Please stop… my head is going round and round…", id: "Udah dong… kepalaku muter-muter…", jp: "や、やめてください…頭がぐるぐるします…" },
  { en: "Tail, is the room spinning, or is it just me…?", id: "Ekor, kamarnya yang muter, atau aku doang…?", jp: "尻尾さん、部屋が回ってるの…それとも私…？" },
  { en: "Ugh… I can see three of you now…", id: "Aduh… kamu kelihatan jadi tiga…", jp: "うう…あなたが三人に見えます…" },
];

export class SpinDetector {
  private prevAngle: number | null = null;
  private steps: { t: number; d: number }[] = [];
  private lastFired = -Infinity;

  constructor(private readonly onSpin: () => void) {}

  /** Feed every cursor position (window CSS px) with her head area. */
  feed(x: number, y: number, head: { x: number; y: number; radius: number }): void {
    const dx = x - head.x;
    const dy = y - head.y;
    const dist = Math.hypot(dx, dy);
    const now = performance.now();
    if (dist < head.radius * RING_MIN || dist > head.radius * RING_MAX) {
      this.prevAngle = null; // left the ring: the next sample starts a new arc
      return;
    }
    const angle = Math.atan2(dy, dx);
    if (this.prevAngle !== null) {
      let d = angle - this.prevAngle;
      if (d > Math.PI) d -= 2 * Math.PI;
      if (d < -Math.PI) d += 2 * Math.PI;
      if (Math.abs(d) <= MAX_STEP) this.steps.push({ t: now, d });
    }
    this.prevAngle = angle;

    this.steps = this.steps.filter((s) => now - s.t <= SPIN_WINDOW_MS);
    const turns = Math.abs(this.steps.reduce((sum, s) => sum + s.d, 0)) / (2 * Math.PI);
    if (turns >= SPIN_TURNS && now - this.lastFired > COOLDOWN_MS) {
      this.lastFired = now;
      this.steps = [];
      this.onSpin();
    }
  }
}

export function pick<T>(items: T[]): T {
  return items[Math.floor(Math.random() * items.length)];
}

// ---------------------------------------------------------------- sleepy at night

/** 0 = awake … 1 = very sleepy, from the local time (smooth between the hours). */
export function drowsinessAt(date = new Date()): number {
  const h = date.getHours() + date.getMinutes() / 60;
  // [hour, level] keyframes over a day, linear in between.
  const keys: [number, number][] = [
    [0, 0.85], [2, 1], [4, 1], [5, 0.7], [6.5, 0.15], [8, 0],
    [21, 0], [22, 0.3], [23, 0.6], [24, 0.85],
  ];
  for (let i = 1; i < keys.length; i++) {
    const [h0, v0] = keys[i - 1];
    const [h1, v1] = keys[i];
    if (h >= h0 && h <= h1) return v0 + ((h - h0) / (h1 - h0)) * (v1 - v0);
  }
  return 0;
}

/**
 * Update her sleepiness every minute; when very sleepy and quiet, nod off now and then
 * (every 3–7 minutes).
 */
export function startSleepiness(opts: {
  setDrowsiness: (level: number) => void;
  doze: () => void;
  busy: () => boolean;
  /** Once per night after 02:00, while the user is still up (see bedtimeDue). */
  bedtime?: () => void;
}): void {
  let nextDoze = performance.now() + 3 * 60_000;
  const tick = () => {
    const level = drowsinessAt();
    opts.setDrowsiness(level);
    if (opts.bedtime && !opts.busy() && bedtimeDue()) {
      opts.bedtime();
      return;
    }
    if (level >= 0.7 && !opts.busy() && performance.now() >= nextDoze) {
      opts.doze();
      nextDoze = performance.now() + (3 + Math.random() * 4) * 60_000;
    }
  };
  tick();
  window.setInterval(tick, 60_000);
}

// ---------------------------------------------------------------- lines (spoken locally)

export const LINES = {
  patShy: [
    { en: "Ehehe… that tickles…", id: "Ehehe… geli…", jp: "えへへ…くすぐったいです…" },
    { en: "M-my ears are getting warm…", id: "T-telingaku jadi anget…", jp: "み、耳が熱くなってきました…" },
  ],
  patHide: [
    { en: "T-too much! I'm hiding now!", id: "K-kebanyakan! Aku sembunyi dulu!", jp: "も、もう無理です！隠れます！" },
    { en: "Th-that's enough pats for today…!", id: "U-udah cukup elus-elusnya buat hari ini…!", jp: "きょ、今日はもうなでなで十分です…！" },
  ],
  pokeNervous: [
    { en: "U-um… is something wrong?", id: "A-anu… ada apa?", jp: "あ、あの…どうかしましたか？" },
    { en: "Eek! Wh-what was that for?", id: "Hiii! K-kenapa sih?", jp: "ひゃっ！な、なんですか？" },
  ],
  pokeAngry: [
    { en: "Hey! Tail says one more poke and he bites!", id: "Ih! Kata Ekor, sekali lagi colek, dia gigit!", jp: "もう！これ以上つついたら、尻尾さんが噛みますよ！" },
    { en: "Stop poking me…! I'm not a button!", id: "Jangan colek-colek terus…! Aku bukan tombol!", jp: "つつかないでください…！私はボタンじゃありません！" },
  ],
  shaken: [
    { en: "P-please don't shake me…!", id: "J-jangan digoyang-goyang…!", jp: "ゆ、揺らさないでください…！" },
    ...DIZZY_LINES.slice(0, 2),
  ],
  stare: [
    { en: "U-um… why are you staring at me…?", id: "A-anu… kenapa ngeliatin aku terus…?", jp: "あ、あの…どうしてじっと見てるんですか…？" },
    { en: "Is… is there something on my face?", id: "A-ada sesuatu di mukaku ya?", jp: "か、顔に何かついてますか…？" },
  ],
  welcomeBack: [
    { en: "Welcome back! I kept your seat warm.", id: "Selamat datang lagi! Kursimu udah aku jagain.", jp: "おかえりなさい！席、温めておきました。" },
    { en: "Oh, you're back! I was starting to get lonely…", id: "Eh, kamu balik! Aku mulai kesepian lho…", jp: "あ、おかえりなさい！ちょっと寂しくなってきたところでした…" },
    { en: "Welcome back~ Did you have a good break?", id: "Selamat datang lagi~ Istirahatnya enak?", jp: "おかえりなさい〜。いい休憩できましたか？" },
  ],
  greetMorning: [
    { en: "Good morning! Did you sleep well?", id: "Selamat pagi! Tidurnya nyenyak?", jp: "おはようございます！よく眠れましたか？" },
    { en: "Morning~ Let's do our best today, okay?", id: "Pagi~ Hari ini semangat bareng ya?", jp: "おはようございます〜。今日も一緒に頑張りましょうね？" },
  ],
  greetDay: [
    { en: "Hello! I'm here if you need me.", id: "Halo! Panggil aku kalau butuh apa-apa ya.", jp: "こんにちは！何かあったら呼んでくださいね。" },
    { en: "Oh, hi! I was waiting for you.", id: "Eh, hai! Aku nungguin kamu lho.", jp: "あ、こんにちは！待ってましたよ。" },
  ],
  greetEvening: [
    { en: "Good evening! How was your day?", id: "Selamat malam! Gimana hari ini?", jp: "こんばんは！今日はどうでしたか？" },
    { en: "Evening already… you worked hard today.", id: "Udah sore aja… kamu hebat hari ini.", jp: "もう夕方ですね…今日もお疲れさまです。" },
  ],
  greetNight: [
    { en: "Still up this late…? I'll keep you company.", id: "Masih begadang…? Aku temenin ya.", jp: "こんな遅くまで…？私がそばにいますね。" },
    { en: "It's really late… don't stay up too long, okay?", id: "Udah malam banget… jangan begadang kelamaan ya?", jp: "もうすごく遅いですよ…あまり夜更かししないでくださいね？" },
  ],
  greetLongAway: [
    { en: "You're back! I missed you, you know…", id: "Kamu balik! Aku kangen tahu…", jp: "おかえりなさい！ずっと寂しかったんですよ…" },
    { en: "It's been days… I'm so glad you came back!", id: "Udah berhari-hari… aku senang banget kamu balik!", jp: "何日ぶりでしょう…戻ってきてくれて嬉しいです！" },
  ],
  greetFirst: [
    {
      en: "H-hello! I'm Huohuo. Nice to meet you… I'll do my best!",
      id: "H-halo! Aku Huohuo. Salam kenal… aku bakal berusaha sebaik mungkin!",
      jp: "は、はじめまして！フォフォです。よろしくお願いします…頑張ります！",
    },
  ],
  wakeUp: [
    { en: "Hwah…! I-I wasn't sleeping! Really!", id: "Hwah…! A-aku nggak tidur kok! Beneran!", jp: "ふわっ…！ね、寝てませんよ！本当です！" },
    { en: "*rubs her eyes* Mmh… welcome back…", id: "*ngucek mata* Mmh… selamat datang lagi…", jp: "むにゃ…おかえりなさい…" },
  ],
  bedtime: [
    { en: "It's past two… please go to sleep soon, okay?", id: "Udah lewat jam dua… cepet tidur ya?", jp: "もう二時を過ぎてますよ…そろそろ寝てくださいね？" },
    { en: "Even Tail is asleep already… shouldn't you rest too?", id: "Ekor aja udah tidur… kamu nggak istirahat juga?", jp: "尻尾さんももう寝ちゃいました…あなたも休みませんか？" },
  ],
} satisfies Record<string, Line[]>;

/** Ready-made idle chatter, by the kind of app in front (idle.rs `app_kind`). */
export const CHATTER = {
  coding: [
    { en: "So many lines of code… you're amazing, you know.", id: "Kodenya banyak banget… kamu keren lho.", jp: "こんなにたくさんのコード…すごいですね。" },
    { en: "If a bug bites, Tail says he'll bite it back!", id: "Kalau digigit bug, kata Ekor dia gigit balik!", jp: "バグに噛まれたら、尻尾さんが噛み返すって言ってます！" },
    { en: "Don't forget to save your work, okay?", id: "Jangan lupa di-save ya?", jp: "ちゃんと保存してくださいね？" },
    {
      en: "*watches the screen quietly* I don't understand it, but it looks important…",
      id: "*diam-diam ngeliatin layar* Aku nggak ngerti, tapi kayaknya penting…",
      jp: "よく分からないけど、大事そうですね…",
    },
  ],
  browser: [
    { en: "Finding anything interesting out there?", id: "Nemu sesuatu yang seru?", jp: "何か面白いもの、見つかりましたか？" },
    { en: "So many tabs… are they all important?", id: "Tab-nya banyak banget… penting semua?", jp: "タブがいっぱい…全部大事なんですか？" },
    { en: "*peeks at the screen* Ooh, what's that?", id: "*ngintip layar* Wah, itu apa?", jp: "あっ、それは何ですか？" },
  ],
  video: [
    { en: "Is it a good one? I'll watch quietly with you.", id: "Seru nggak? Aku ikut nonton diam-diam ya.", jp: "面白いですか？私も静かに一緒に見ますね。" },
    { en: "*hugs her tail* N-nothing scary in this one, right…?", id: "*meluk ekornya* N-nggak ada yang serem kan…?", jp: "こ、怖いのは出てきませんよね…？" },
  ],
  music: [
    { en: "This song is nice… Tail is swaying along.", id: "Lagunya enak… Ekor ikut goyang.", jp: "いい曲ですね…尻尾さんも揺れてます。" },
    { en: "Music makes everything a little less scary.", id: "Kalau ada musik, semuanya jadi nggak terlalu serem.", jp: "音楽があると、ちょっとだけ怖くなくなります。" },
  ],
  chat: [
    { en: "Talking with friends? That's nice.", id: "Lagi ngobrol sama temen? Asyik ya.", jp: "お友達とお話ですか？いいですね。" },
    { en: "Say hi to them from me… if that's okay.", id: "Titip salam dari aku ya… kalau boleh.", jp: "よかったら、私からもよろしくって伝えてください。" },
  ],
  work: [
    { en: "You're working so hard… I'm cheering for you!", id: "Kamu kerja keras banget… aku dukung terus!", jp: "すごく頑張ってますね…応援してます！" },
    { en: "One step at a time. You've got this.", id: "Pelan-pelan aja. Kamu pasti bisa.", jp: "一歩ずつで大丈夫です。あなたならできます。" },
  ],
  other: [
    { en: "I'm right here if you need me.", id: "Aku di sini kalau kamu butuh.", jp: "何かあったら、ここにいますからね。" },
    { en: "*hums softly* …Oh! Was I being too loud?", id: "*bersenandung pelan* …Eh! Aku berisik ya?", jp: "あっ！うるさかったですか？" },
  ],
  care: [
    { en: "Have you had some water lately?", id: "Udah minum air belum?", jp: "最近、お水飲みましたか？" },
    { en: "Rest your eyes for a moment, okay? Look at something far away.", id: "Istirahatin matanya sebentar ya? Coba lihat yang jauh.", jp: "少し目を休めてくださいね。遠くを見てみてください。" },
    { en: "Let's stretch a little! Arms up~", id: "Yuk peregangan dikit! Tangan ke atas~", jp: "ちょっとストレッチしましょう！腕を上に〜" },
    { en: "How about a tiny break? I'll keep watch.", id: "Istirahat sebentar yuk? Aku yang jagain.", jp: "少し休憩しませんか？私が見張ってますから。" },
  ],
  lateNight: [
    { en: "It's getting really late… just a little more, then sleep?", id: "Udah malam banget… dikit lagi terus tidur ya?", jp: "もうすごく遅いですよ…あと少ししたら寝ませんか？" },
    { en: "Even the spirits are asleep now… *yawns*", id: "Hantu-hantu aja udah tidur… *menguap*", jp: "幽霊さんたちももう寝てますよ…ふぁぁ" },
  ],
} satisfies Record<string, Line[]>;

export type AppKind = keyof typeof CHATTER;

/** A ready-made remark: late at night a sleepy one, otherwise about the app in front or care. */
export function chatterLines(kind: string, date = new Date()): Line[] {
  const h = date.getHours();
  if (h >= 23 || h < 5) return CHATTER.lateNight;
  const own = CHATTER[(kind in CHATTER ? kind : "other") as AppKind];
  return Math.random() < 0.6 ? own : CHATTER.care;
}

/** A local start-up greeting (when Claude is not ready): time of day and how long they were away. */
export function greetingLines(awaySecs: number | null, date = new Date()): Line[] {
  if (awaySecs === null) return LINES.greetFirst;
  if (awaySecs >= 2 * 86_400) return LINES.greetLongAway;
  const h = date.getHours();
  if (h >= 5 && h < 11) return LINES.greetMorning;
  if (h >= 11 && h < 17) return LINES.greetDay;
  if (h >= 17 && h < 22) return LINES.greetEvening;
  return LINES.greetNight;
}

// ---------------------------------------------------------------- pats & pokes

/** Clicks on the same zone, each within this long of the previous one, form a streak. */
const STREAK_GAP_MS = 1500;

export class TapStreak {
  private zone: string | null = null;
  private count = 0;
  private last = -Infinity;

  /** Register a tap; returns its position in the current streak (1, 2, 3…). */
  tap(zone: "head" | "body"): number {
    const now = performance.now();
    if (zone !== this.zone || now - this.last > STREAK_GAP_MS) this.count = 0;
    this.zone = zone;
    this.last = now;
    return ++this.count;
  }
}

// ---------------------------------------------------------------- shaken while dragged

/** Direction changes needed within the window, and the travel that counts as a swing. */
const SHAKE_REVERSALS = 5;
const SHAKE_WINDOW_MS = 1600;
const SHAKE_MIN_SWING = 40;

export class ShakeDetector {
  private lastX: number | null = null;
  private dir = 0;
  private swing = 0;
  private reversals: number[] = [];
  private lastFired = -Infinity;

  constructor(private readonly onShake: () => void) {}

  /** Feed window positions (any px unit) while she is moved. */
  feed(x: number): void {
    const now = performance.now();
    if (this.lastX !== null) {
      const dx = x - this.lastX;
      const dir = Math.sign(dx);
      if (dir !== 0) {
        if (dir === -this.dir && this.swing >= SHAKE_MIN_SWING) {
          this.reversals.push(now);
          this.swing = 0;
        }
        if (dir !== this.dir) this.swing = 0;
        this.dir = dir;
        this.swing += Math.abs(dx);
      }
    }
    this.lastX = x;
    this.reversals = this.reversals.filter((t) => now - t <= SHAKE_WINDOW_MS);
    if (this.reversals.length >= SHAKE_REVERSALS && now - this.lastFired > COOLDOWN_MS) {
      this.lastFired = now;
      this.reversals = [];
      this.onShake();
    }
  }
}

// ---------------------------------------------------------------- staring at her face

const STARE_MS = 4000;
/** "On her face": within this fraction of her look radius from her eyes. */
const FACE_RADIUS = 0.3;
const STARE_COOLDOWN_MS = 45_000;

export class StareDetector {
  private timer: number | undefined;
  private lastFired = -Infinity;

  constructor(private readonly onStare: () => void) {}

  /** Cursor events only come while it moves: resting on her face lets the timer run out. */
  feed(x: number, y: number, head: { x: number; y: number; radius: number }): void {
    const onFace = Math.hypot(x - head.x, y - head.y) <= head.radius * FACE_RADIUS;
    window.clearTimeout(this.timer);
    this.timer = undefined;
    if (!onFace || performance.now() - this.lastFired < STARE_COOLDOWN_MS) return;
    this.timer = window.setTimeout(() => {
      this.lastFired = performance.now();
      this.onStare();
    }, STARE_MS);
  }
}

// ---------------------------------------------------------------- once per night

/** True once per night (02:00–05:00) — remembered across hibernation via localStorage. */
export function bedtimeDue(date = new Date()): boolean {
  const h = date.getHours();
  if (h < 2 || h >= 5) return false;
  const night = date.toDateString();
  try {
    if (localStorage.getItem("l2c:bedtime") === night) return false;
    localStorage.setItem("l2c:bedtime", night);
  } catch {
    // storage unavailable: at worst she says it again after a restart
  }
  return true;
}

// ---------------------------------------------------------------- head pats (rubbing)

/** Travel (px) in one direction before a change of direction counts as a stroke. */
const STROKE_MIN = 12;

/** Counts back-and-forth strokes while the user rubs her head (horizontal or vertical). */
export class PatDetector {
  private last: { x: number; y: number } | null = null;
  private dir = { x: 0, y: 0 };
  private run = { x: 0, y: 0 };
  strokes = 0;

  reset(): void {
    this.last = null;
    this.dir = { x: 0, y: 0 };
    this.run = { x: 0, y: 0 };
    this.strokes = 0;
  }

  /** Returns true when this move completed a new stroke. */
  feed(x: number, y: number): boolean {
    if (!this.last) {
      this.last = { x, y };
      return false;
    }
    let stroke = false;
    for (const axis of ["x", "y"] as const) {
      const d = (axis === "x" ? x : y) - this.last[axis];
      const dir = Math.sign(d);
      if (dir === 0) continue;
      if (dir !== this.dir[axis]) {
        if (this.dir[axis] !== 0 && this.run[axis] >= STROKE_MIN) stroke = true;
        this.dir[axis] = dir;
        this.run[axis] = 0;
      }
      this.run[axis] += Math.abs(d);
    }
    this.last = { x, y };
    if (stroke) this.strokes++;
    return stroke;
  }
}
