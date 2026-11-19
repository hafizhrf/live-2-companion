// Model-specific mapping for huohuo (shared with the AI output protocol `@mood <name>`).
// Names in the model are pinyin:
//   haoqi 好奇 curious · keshui 瞌睡 dozing · yaotou 摇头 head shake · zhentou 枕头 pillow
//   baozhen 抱枕 hug pillow · qizi 旗子 flag · linghun 灵魂 spirit (tail) · white eyes 白眼
// Verify visually via right-click → "Preview mood".
import type { PropSpec } from "./rig";

export interface MoodSpec {
  expression?: string;
  motion?: string;
}

export const MOODS = {
  neutral: {},
  happy: { motion: "haoqi" },
  curious: { motion: "haoqi" },
  sleepy: { motion: "keshui" },
  no: { motion: "yaotou" },
  shy: { motion: "zhentou" }, // pillow hug; the pillow itself only shows if the Pillow prop is on
  excited: { motion: "qizi" },
  thinking: { motion: "linghun" },
  angry: { expression: "angry" },
  sad: { expression: "cry" },
  shocked: { expression: "white eyes" },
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
