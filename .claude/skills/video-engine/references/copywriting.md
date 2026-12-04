# Copywriting for 12–20 s vertical videos

Viewers decide in about 1.5 s, and most watch muted. Every scene is one idea, readable in one glance.

## Structure (what `gen-specs` produces and what hand-written specs should follow)

1. **Hook (scene 1, ~2.4 s)**: a headline of ≤ 7 words with an optional 1–3-word kicker. It is on screen at
   frame 0 because of the engine's pre-roll. Patterns that work:
   - A surprising number: "Lightning is hotter than the Sun"
   - A direct question: "How much protein do you need?"
   - A contrarian claim: "Motivation fades. Systems don't."
   - A concrete promise: "Breakfast ready in 10 seconds"
   - Call out the audience: "Renters, read this"
2. **3–5 beats (2.4–4.2 s each)**: one per scene. Mix block types so the video has rhythm:
   - `stat_counter`: a big number plus a ≤ 6-word label. Numbers are the most thumb-stopping element.
   - `bullet_list`: 2–4 items of ≤ 5 words and a ≤ 4-word title.
   - `headline` + `sub`: a statement of ≤ 8 words with a ≤ 9-word qualifier.
   - `quote`: ≤ 14 words with an author.
   - `bar_chart`: 2–5 bars with short labels and a ≤ 5-word title.
   - `progress_bar`: a percentage with a ≤ 6-word label.
3. **CTA (last scene, ~2.8 s)**: 2–4 words starting with a verb. Add a `sub` ("Link in bio", "Follow for more").

## Rules

- **Real copy**, never lorem ipsum. Numbers should be specific ($849K, 7 min, 1.4 g). Round numbers read as made up.
- **Reading time**: the engine budgets 1.4 s + words / 3.3 s per scene. If a beat needs more, split it.
- **One idea per scene.** Two facts make two scenes.
- **Write for the style.** Kinetic and brutalist want short, punchy caps-friendly phrases. Luxury wants
  restrained and declarative ("Six bedrooms, one infinity pool"). Playful can joke. Corporate stays factual.
- **No characters the font lacks.** The engine silently swaps curly quotes, dashes, ellipses, bullets and → for
  ASCII look-alikes when a font lacks them. Anything else, emoji included, renders as **'?'**, with a
  `font has no glyph` warning. Use `icon` layers instead of emoji.
- **Kicker** = category or context (`JUST LISTED`, `ZONE 2`, `PASTA HACK`), 1–3 words.
- **Counters**: put the unit in `prefix`/`suffix` (`"prefix": "$", "suffix": "K"`), not in `label`.
  Use `decimals` for 8.3. Use `from` to count *down* or from a baseline.
- **Charts**: `unit: "$"` renders "$1,890", while `unit: "g"` renders "120g". Values should differ visibly: a
  600 vs 10 ratio leaves tiny bars, which is fine for drama but give them labels.
- **CTA verbs**: Book, Save, Try, Grab, Start, Shop, Follow, Join, Pre-save, Claim.

## Niche cheat sheet

| Niche | Hook angle | Beat staples | CTA |
|---|---|---|---|
| Real estate | Price or one striking feature | beds/baths stat, 3 features, price counter | Book a private tour |
| Fitness | A myth or a specific protocol | minutes/reps stat, a 3-step routine, a progress chart | Try it this week |
| Finance | The money you're losing | % or $ stat, rule-of-thumb bullets, a comparison chart | Run your own numbers |
| Cooking | Time or result ("in 10 minutes") | temperature/time stat, 3 steps, a ratio chart | Save this recipe |
| Travel | Superlative place fact | distance/height stat, "Don't miss" bullets, best season | Plan your trip |
| Tech news | What changed and why it matters | spec stat, who's affected, a before/after chart | Follow for explainers |
| Motivation | A contrarian line | quote, 3 tiny habits, a 1% compounding stat | Start today |
| Science | A counter-intuitive fact | the number, a why-it-works headline, a comparison chart | Share this fact |
| Music promo | Release date and name | track count, a feature list, a tour cities chart | Pre-save now |
| E-commerce | The problem it kills | key spec stat, what's in the box, the price | Shop the drop |
