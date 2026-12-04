# Media: video clips, audio tracks, captions

The engine can bring in real footage, voice-over, music and subtitles. ffmpeg decodes them (it's
already required for encoding), and everything is still composited by the engine, so a clip can be
masked, blended, grouped, keyframed or placed behind script layers like any other layer.
Working example: `video-engine/demos/media_demo.json` (full-bleed footage, a picture-in-picture clip
with its own sound, a voice-over, ducked music and word-highlighted captions).

Paths are relative to the spec file. Every media file is probed when the spec is validated, so a
missing file, a file without a video stream (for a `video` layer) or without audio (for a track)
fails validation rather than rendering.

## `video` layer

```jsonc
{ "type": "video", "path": "media/clip.mp4",
  "w": 1080, "h": 1920,       // box size in units or "N%"; default: full canvas width, height from the clip's aspect
  "fit": "cover",             // cover (fill the box, crop the overflow) | contain (fit inside, no crop)
  "trim": 2.5,                // skip this many seconds of the source
  "speed": 1.0,               // 0.1..10; 2 = twice as fast
  "loop": false,              // loop the clip; otherwise its last frame holds when it runs out
  "volume": 0,                // > 0 plays the clip's own sound (an sfx-role track); 0 = silent
  "radius": 0,                // rounded corners, in units
  "start": 0, "x": 0.5, "y": 0.5, "enter": "fade", "keyframes": { ... }   // common fields work
}
```

- **Timing:** the clip starts playing at the layer's `start` and follows the clock of its scene or
  group. A group's `speed` and `loop` also apply to it. Frame *n* of the output shows source time
  `trim + (t - start) × speed`.
- **Clip audio** (`volume > 0`) is placed on the timeline for the layer's visible span, sped up or
  slowed down with the clip. It is skipped, with a warning, inside looping groups and for looped clips.
- **Cost:** about 11 MB of memory traffic per 1080x1920 frame. A full-bleed clip under text renders at
  about 3× realtime on a 20-thread machine; `media_demo` renders 17.4 s in about 6 s. A clip drawn
  with rotation, scaling (including enter animations such as `pop`) or rounded corners goes through a
  slower path than an untransformed one, so keep big clips untransformed where you can.

## `tracks`: audio files on the timeline

```jsonc
"tracks": [
  { "path": "media/voice.wav", "role": "voice" },
  { "path": "media/music.m4a", "role": "music", "volume": 0.55, "loop": true },
  { "path": "media/whoosh.wav", "role": "sfx", "start": 3.2 }
]
```

| Key | Default | Meaning |
|---|---|---|
| `path` | required | Any audio ffmpeg reads (wav, mp3, m4a, ogg, flac), or a video file's sound |
| `role` | `voice` | `voice`, `music` (ducks under voice) or `sfx` |
| `start` | 0 | Seconds into the *video* (global time, not scene time) |
| `trim` | 0 | Seconds skipped at the start of the file |
| `duration` | to the end | Seconds to play (the video's end always cuts it) |
| `volume` | 1 | Linear gain. File tracks keep their own level; they aren't normalised |
| `fade_in` / `fade_out` | music 0.5 / 1.0; other roles 0 / 0.05 | Seconds |
| `loop` | false | Repeat the file until the duration or the end of the video |

**Ducking:** while a voice track is audible, music (music tracks *and* the synthesized score) drops to
`audio.duck` × its level (default 0.3). The duck attacks in 0.06 s, ignores pauses shorter than 0.25 s
and releases over 0.45 s. Set `"audio": {"duck": 1}` to turn it off.

**The synth:** `audio.synth` defaults to `true` unless a `music` track is present. `"synth": false`
removes the procedural score **and** its scene-cut whooshes and hits, so add `sfx` tracks if you
still want transition sounds. A soft limiter on the master (above 0.9, about −1 dBFS) stops loud tracks from clipping.

## `captions`

```jsonc
"captions": {
  "cues": [ { "start": 0.2, "end": 2.1, "text": "No editing app touched this video.",
              "words": [0.2, 0.42, 0.7, 1.0, 1.3, 1.5] } ],   // optional: one start time per word
  // or "srt": "media/subs.srt"
  "mode": "word",          // word: highlight the word being spoken | line: plain subtitles
  "y": 0.78, "size": 62, "font": "accent", "color": "#FFFFFF", "highlight": "accent",
  "box": "#000000@0.55",   // or "none"
  "max_width": 0.84, "uppercase": false, "pop": true
}
```

- Captions are drawn above every scene and transition, in global time.
- **Word times:** without `words`, the engine spreads the words over the cue in proportion to their
  length. That's fine for plain subtitles but drifts for word highlighting. Use real word times from
  the speech engine or an aligner when you have them.
- Keep cues to about 6 words. A cue that wraps to more than 2 lines produces a warning.
- SRT files may use `,` or `.` before the milliseconds. Simple tags such as `<i>` are removed.

## Making voice-over offline (Windows)

`System.Speech` (SAPI) produces a WAV plus per-word times with no network access:

```powershell
Add-Type -AssemblyName System.Speech
$synth = New-Object System.Speech.Synthesis.SpeechSynthesizer
$script:words = @()
$synth.add_SpeakProgress({ param($o, $e)
  # AudioPosition is in 16 kHz units although the WAV is 22.05 kHz: rescale.
  $script:words += [pscustomobject]@{ word = $e.Text; t = [math]::Round($e.AudioPosition.TotalSeconds * 16000 / 22050, 3) } })
$synth.SetOutputToWaveFile("$PWD\voice.wav")
$synth.Speak("Every frame is code.")
$synth.Dispose()
$script:words | ConvertTo-Json | Out-File voice_words.json -Encoding utf8
```

Group the words into cues of about 6 and use each word's `t` in `words`. PowerShell variable names
ignore case, so `$s` and `$S` are the same variable. Check that the first word starts where the captions
say with `ffmpeg -i voice.wav -af silencedetect=n=-35dB:d=0.25 -f null -`.

## Syncing a video to a voice-over (any language)

With a TTS engine that returns per-character timestamps (ElevenLabs `text_to_speech` with
`with_timestamps`, saved as `{characters, character_start_times_seconds, ...}` next to the mp3), let
the narration drive the timing instead of guessing it:

- Record **one clip per scene**. Each scene then lasts `max(design length, lead + clip length + ~0.8 s)`,
  and the clip goes on a `voice` track at `scene start + lead` (lead ≈ 0.35 s, so the voice comes in
  just after the cut).
- Find a beat by searching the joined `characters` for the word that names it and taking
  `character_start_times_seconds[index]`. Start captions when their sentence starts, and fire
  animation beats on their word: "zoom in", "the curve", "the tangent".
- Put the beat times in a script layer's `params` (`P.z0`, …) instead of literals in the code, so one
  script serves every language. Labels drawn by the script (`P.zoom_label`) go in `params` too.
- Worked example: `video-engine/demos/src/make_differential.py` builds the English
  (`what_is_a_differential.json`) and Georgian (`what_is_a_differential_ka.json`, clips in
  `demos/media/ka/`) versions from the same scripts.
- Loudness-normalise TTS clips before mixing (`ffmpeg -i n1.mp3 -af loudnorm=I=-16:TP=-1.5 n1.norm.wav`):
  file tracks keep their own level, and raw clips can sit 3-5 dB under the target. Timing is unchanged.
- Check the result: band-limited RMS around each clip start shows the voice coming in where the
  track says it does (`highpass=f=300,lowpass=f=3500,asetnsamples=4410,astats=metadata=1:reset=1`).

Georgian (Mkhedruli) renders with the default Windows fonts. Segoe UI covers it, and `uppercase`
gives Mtavruli. Georgian words run long, so give captions a `max_width` of about 0.86 and expect two lines.

## Pitfalls

- **Captions double up during the highlight pop.** The plain word is hidden while its highlighted twin
  is shown; keep `pop` scale small (it's 1.1) so neighbours don't overlap.
- **Clip frames are decoded on demand.** Previews of out-of-order frames restart the decoder, which
  is fine. A clip that loops many times inside a long scene restarts at every wrap (cheap for short clips).
- **Upscaling.** A small source in a large box is scaled up by ffmpeg (bicubic) and looks soft. Use
  footage at least as large as its box.
