# Japanese review checklist

**Status: not reviewed by a native speaker.** Every Japanese string below was written by the assistant. They are meant to be read on a tiny OLED, so they are written **only in hiragana and katakana** (the 8x8 font has no kanji). A native reviewer should check naturalness, politeness level and tone for each creature, and whether kana-only text reads well to the audience (it reads childlike by design).

## How to review
1. Read each row. Edit `content/personalities.json` (and `crates/strandlings-core/src/runner.rs`, `default_level_names`).
2. Keep it kana-only. `{item}` is replaced with the item name. Test: `cargo test -p strandlings-agent` fails if a kanji slips in.
3. To see it on a badge, type in the serial console: `msg <text>`.

## Creature lines

| Creature | Kind | English | Japanese (current) | Reviewer notes |
|---|---|---|---|---|
| byte | greetings | Hi! I'm Byte. What is this place? Let's explore! | やあ！ぼくはByte。ここはどこ？たんけんしよう！ | |
| byte | compliments | Cool {item}! That looks ready for an adventure. | {item}いいね！ぼうけんにぴったり！ | |
| kernel | greetings | Oh. I'm awake. Try to contain your excitement. I'm Kernel. | ふーん、おきたよ。ぼくはKernel。まあ、よろしく。 | |
| kernel | compliments | Fine. That {item} is acceptable. Almost good. | {item}、わるくないね。まあまあかな。 | |
| null | greetings | ...h-hello? I'm Null. Is it okay if I stay close? | …こ、こんにちは？ぼくはNull。そばにいてもいい？ | |
| null | compliments | I... like your {item}. It's really nice. | {item}、すごくすてきだとおもう。 | |
| nova | greetings | I'm Nova! I'm awake, I'm ready, let's DO things! | ぼくはNova！おきたよ、じゅんびオッケー、なにかやろう！ | |
| nova | compliments | WOW, that {item} is so creative! Love it! | わあ、{item}すごくクリエイティブ！だいすき！ | |

## Runner screen names (defaults used when the model gives none)

| # | English | Japanese (current) | Reviewer notes |
|---|---|---|---|
| 1 | Warm-up | ウォームアップ | |
| 2 | Rhythm | リズム | |
| 3 | Switchback | ジグザグ | |
| 4 | Rush | ダッシュ | |
| 5 | Final run | ラスト | |

## Text written by the model

When the display locale is `ja`, the prompts ask the model for "Japanese written only in hiragana and katakana (no kanji)" for greetings, quest text and the runner world (title, story, screen names). The model can still slip a kanji in; the badge then shows `?` for that character. A reviewer should read a few real outputs, not only the fixed strings above.

## Not covered

* The web dashboard, owner app and passport have no Japanese UI text.
* Kanji and any other character outside hiragana, katakana and a few marks appear as `?` on the badge.
