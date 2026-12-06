# OpenSoundpad

An open-source **Soundpad alternative** written in Rust. Play sounds and music into your microphone
in voice chat, with global hotkeys, categories, a hotbar, recording, text-to-speech, Soundpad
`*.spl` sound lists and the Soundpad Remote Control API.

![platform](https://img.shields.io/badge/platform-Windows-0078d4) ![license](https://img.shields.io/badge/license-MIT-green)

## Features

- **Play into voice chat** — route sounds to the microphone (virtual cable), the speakers, or both.
  An installed VB-CABLE / VoiceMeeter is detected automatically on first start.
- **Live microphone passthrough** with adjustable delay and gain.
- **Web import** — websites that offer an *Add to Soundpad* button (`soundpad://` links) work with
  one click: press **Download sounds**, click links on the site, then **Done** adds them all.
- **Global hotkeys** — no admin rights, no keyboard hook. Press a hotkey in any application.
- **Categories** — nested tree, search, drag & drop files, reorderable sound list.
- **Hotbar** — 8 slots × pages, playable from the UI or hotkeys.
- **Recording** — record your microphone into the library, peak meter, configurable time limit.
- **Text to speech** — Windows speech synthesis saved as a normal sound.
- **Editing tools** — rename, volume, loop, play mode per sound, trim, normalize, duplicate.
- **Wide format support** — MP3, WAV, FLAC, OGG/Opus, M4A/AAC, AIFF, WMA and more through
  [Symphonia](https://github.com/pdeljanov/Symphonia); video and exotic containers (MP4, MKV, WebM,
  MOV, AVI, …) through FFmpeg when it is installed.
- **Export all sounds as one file** — join the whole library into a single Opus/MP3/M4A/WAV file with
  optional loudness normalization. Opus at 64 kbps usually shrinks a collection 8–12×.
- **Soundpad compatibility**
  - Import and export Soundpad `*.spl` sound lists (categories, hotkeys, play counts, hotbar).
  - Remote Control API 1.1.2 over the named pipe `\\.\pipe\sp_remote_control` — works with
    Stream Deck plugins, `soundpad.js`, AutoHotkey scripts and other clients.
  - Same default library location on import: `%APPDATA%\Leppsoft\soundlist.spl`.

## Install

Download the latest release and run `OpenSoundpad.exe`, or build from source:

```powershell
git clone https://github.com/w1zzyakik/OpenSoundpad
cd OpenSoundpad
cargo build --release
```

The binary is at `target\release\OpenSoundpad.exe`. Rust 1.75+ is required.

FFmpeg is optional but recommended — put `ffmpeg.exe` on `PATH` (or in `C:\FFmpeg\bin`) to enable
video files and exotic formats. Without FFmpeg the app still plays everything Symphonia supports.

## Sending sounds to voice chat

1. Install a virtual audio cable, for example [VB-CABLE](https://vb-audio.com/Cable/).
2. In **Settings → Audio** press **Detect virtual cable**, or pick the devices manually:
   - **Speakers** — your headphones.
   - **Microphone output** — the virtual cable input (e.g. `CABLE Input`).
   - **Microphone input** — your real microphone.
3. In Discord/TeamSpeak/Steam etc. select `CABLE Output` as the microphone.

Enable *Mix live microphone into the virtual mic* if you want your voice and the sounds on the same
line. *Sound delay on mic* compensates for Bluetooth or processing latency.

## Adding sounds from websites

Soundpad 4.0 lets sites push sounds with a `soundpad://sound/url/<https url>` link. OpenSoundpad
registers the same `soundpad://` scheme (current user, no admin rights) and understands both forms
from the Soundpad manual, including the `/internal-sound-id/<id>/` variant.

1. Press **Download sounds** — the download window opens and enters collect mode.
2. Click the *Add to Soundpad* button on any compatible site. Each link is downloaded into the queue
   (shown with *queued / downloading / ready*).
3. Press **Done — add N sound(s)** to put everything into your library, or **Cancel** to discard.

Links clicked while OpenSoundpad is running are forwarded to the running instance; links clicked
while it is closed start it and are imported immediately. The same is available over the Remote
Control API as `DoImportUrl("https://…")`. Downloads land in the recordings folder.

The handler can be switched off in **Settings → Web import**.

## Soundpad Remote Control API

While OpenSoundpad is running it listens on `\\.\pipe\sp_remote_control`. Commands are the same as
Soundpad Remote Control 1.1.2:

```
GetVersion()                       -> 4.0.0
GetSoundFileCount()                -> 42
DoPlaySound(3, true, true)         -> R-200
GetSoundlist()                     -> <Soundlist>…</Soundlist>
```

Close Soundpad while OpenSoundpad is running — both cannot own the same pipe.

## Data

| What | Where |
|------|-------|
| Library | `%APPDATA%\OpenSoundpad\library.json` |
| Settings | `%APPDATA%\OpenSoundpad\settings.json` |
| Recordings, TTS, normalized and trimmed copies, web downloads | `%APPDATA%\OpenSoundpad\recordings\` |

The library is plain JSON, so it is easy to back up, diff or script.

## Known limitations

- Windows only for now (the audio engine and hotkeys are cross-platform, the pipe server is not).
- Hotkeys capture keyboard keys only; mouse buttons are not supported.
- The remote control pipe speaks the documented 1.1.2 protocol; undocumented Soundpad internals
  (licensing, trial checks, its own audio driver) are not emulated.
- Reverse-engineered only for interoperability; no Soundpad code or assets are included.

## License

MIT. Not affiliated with Leppsoft. Soundpad is a trademark of its owner.
