// Model-specific mapping for huohuo (shared with the AI output protocol `@mood <name>`).
// Names in the model are pinyin:
//   haoqi 好奇 curious · keshui 瞌睡 dozing · yaotou 摇头 head shake · zhentou 枕头 pillow
//   baozhen 抱枕 hug pillow · qizi 旗子 flag · linghun 灵魂 spirit (tail) · white eyes 白眼
// Verify visually via right-click → "Preview mood".
import type { PropSpec } from "./rig";

export interface MoodSpec {
  /** Model expression overlay (angry = dark face, cry = tears, white eyes = shock). */
  expression?: string;
  /** One-shot motion (a gesture). */
  motion?: string;
  /** Face parameter targets held while the mood lasts (see Rig.setFace). Eye*Open = multiplier. */
  face?: Record<string, number>;
}

// Face building blocks. Brow angle > 0 = troubled (inner ends up), < 0 = angry.
const SMILE = { ParamEyeLSmile: 1, ParamEyeRSmile: 1, ParamMouthForm: 1 };
const TROUBLED = { ParamBrowLAngle: 0.8, ParamBrowRAngle: 0.8 };
const WIDE_EYES = { ParamEyeLOpen: 1.3, ParamEyeROpen: 1.3 };
const BROWS_UP = { ParamBrowLY: 0.8, ParamBrowRY: 0.8 };

export const MOODS = {
  neutral: {},
  happy: { face: { ...SMILE, ParamCheek: 0.3, ParamBrowLY: 0.3, ParamBrowRY: 0.3 } },
  excited: { motion: "haoqi", face: { ...WIDE_EYES, ...BROWS_UP, ParamMouthForm: 1, ParamCheek: 0.6 } },
  curious: {
    motion: "haoqi",
    face: { ParamBrowLY: 0.6, ParamBrowRY: 0.2, ParamEyeLOpen: 1.1, ParamEyeROpen: 1.1, ParamMouthForm: 0.2 },
  },
  // Just a blush (no gesture): being stared at, small compliments.
  blush: { face: { ParamCheek: 1, ParamEyeLSmile: 0.3, ParamEyeRSmile: 0.3, ParamMouthForm: 0.2, Param110: -0.2 } },
  // Pillow hug; the pillow itself only shows if the Pillow prop is on.
  shy: { motion: "zhentou", face: { ParamCheek: 1, ParamEyeLSmile: 0.5, ParamEyeRSmile: 0.5, ParamMouthForm: 0.4, Param110: -0.4 } },
  // Her default timid state: worried brows, small wobbly mouth.
  nervous: { face: { ...TROUBLED, ParamBrowLY: 0.3, ParamBrowRY: 0.3, ParamMouthForm: -0.4, Param116: 0.3 } },
  // Hides behind her talisman flag.
  scared: { motion: "qizi", face: { ...TROUBLED, ...WIDE_EYES, ParamBrowLY: 0.6, ParamBrowRY: 0.6, ParamMouthForm: -0.8 } },
  surprised: { face: { ...BROWS_UP, ParamEyeLOpen: 1.4, ParamEyeROpen: 1.4, ParamMouthForm: -0.2 } },
  shocked: { expression: "white eyes", face: { ...WIDE_EYES, ...BROWS_UP, ParamMouthForm: -0.5 } },
  sad: {
    face: { ...TROUBLED, ParamBrowLY: -0.3, ParamBrowRY: -0.3, ParamEyeLOpen: 0.7, ParamEyeROpen: 0.7, ParamMouthForm: -1, Param110: -0.3 },
  },
  crying: {
    expression: "cry",
    face: { ...TROUBLED, ParamEyeLOpen: 0.6, ParamEyeROpen: 0.6, ParamMouthForm: -1, Param110: -0.4 },
  },
  angry: {
    expression: "angry",
    face: { ParamBrowLAngle: -1, ParamBrowRAngle: -1, ParamBrowLY: -0.6, ParamBrowRY: -0.6, ParamMouthForm: -0.7 },
  },
  sleepy: { motion: "keshui", face: { ParamEyeLOpen: 0.4, ParamEyeROpen: 0.4, ParamBrowLY: -0.3, ParamBrowRY: -0.3 } },
  no: { motion: "yaotou", face: { ParamBrowLAngle: 0.5, ParamBrowRAngle: 0.5, ParamMouthForm: -0.5 } },
  thinking: { motion: "linghun", face: { ParamBrowLY: 0.3, ParamBrowRY: -0.2, ParamMouthForm: -0.2, Param116: 0.5 } },
} as const satisfies Record<string, MoodSpec>;

export type Mood = keyof typeof MOODS;

export const MOOD_NAMES = Object.keys(MOODS) as Mood[];

export function isMood(name: string): name is Mood {
  return name in MOODS;
}

/**
 * Toggleable props. While a prop is off its parameters are pinned to their defaults, so no mood,
 * motion or expression can make it appear. Values mirror the model's `baozhen.exp3.json`.
 */
export const PROPS = {
  pillow: {
    label: "Pillow",
    // 抱枕 hug pillow · 抱枕动画抬手 raise hand · 枕头落下 pillow drop · 枕头显示消失 pillow visible ·
    // 左手显示消失 left hand swap
    params: { Param99: 1, Param119: 1, Param120: 1, Param121: 1, Param122: 1 },
  },
} as const satisfies Record<string, PropSpec & { label: string }>;

export type PropName = keyof typeof PROPS;

export const PROP_NAMES = Object.keys(PROPS) as PropName[];
