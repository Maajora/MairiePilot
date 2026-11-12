# LocalPilot

A private AI assistant that runs on your own computer. LocalPilot looks at your PC, recommends the open-weight model from Hugging Face that suits it, installs it, and gives you a chat window — plus your documents, OpenProject, and specialised personas.

Native desktop app for Windows, macOS and Linux, written in Rust (egui). No browser, no web server, no account.

## What it does

- **This PC & models** — reads processor, memory, graphics card and disk, gives an AI score, and recommends a specific model and quantisation (with a higher-quality and a faster alternative). One click installs it. "Test speed" measures real tokens per second, and each model shows roughly how many conversations it can hold at the same time on this computer.
- **Chat** — conversations are saved locally; answers stream in with formatting. "Think longer" turns on step-by-step reasoning for models that support it.
- **Pictures and calendar** — attach or drop a picture into the chat (needs a model that can see images). "Add to calendar" finds the events in the conversation — a photo of a timetable, a message with dates — lets you correct them, then opens them in your calendar app or saves an `.ics` file to import into Google Calendar.
- **Calendar (Mac)** — with access allowed on the Connections page, the assistant reads your calendar and adds, moves or deletes events in chat, across every account set up in the Mac's Calendar app (iCloud, Google, Exchange). Each change is shown for approval first.
- **Mail** — connect a mailbox (IMAP/SMTP). The model summarises each message and flags the ones waiting for an answer. Type what the answer should say; it writes the reply; you read and edit it, and it is sent only when you press Send. The mailbox is opened read-only and the password is kept in the system keychain.
- **Documents & NAS** — add a folder (local, mapped network drive or `\\server\share`). PDF, Word, text, Markdown, CSV and HTML files are indexed on this PC and quoted in answers, with the file named.
- **Connections** — OpenProject: the assistant can list projects and work packages, and create work packages or comments after you approve each one. Also shows the address other apps can use to reach your local models.
- **Shared AI** — on a powerful computer, tick "Let other computers on this network use this computer's AI" (Connections). Add each person there to give them their own access code. On the others, press "Find computers", pick it and type that code. They then work as usual while the models run on the powerful one. Several people can use it at once, each with the model they choose; the host shows who is active, and removing a person cuts off only them.
- **Personas & training** — give a model a role (a secretary template is included) with instructions and example exchanges; ready in seconds. Experimental: LoRA fine-tuning on your examples.

## Install

| System  | How |
|---------|-----|
| macOS   | Open `LocalPilot-…​.dmg`, drag LocalPilot to Applications, open it. |
| Windows | Unzip and double-click `LocalPilot.exe`. Nothing to install. |
| Linux   | Unpack the `.tar.gz` and run `./LocalPilot`. |

The builds are not signed with a paid developer certificate, so the first launch of a *downloaded* copy shows a warning: on macOS, right-click the app → Open (or System Settings → Privacy & Security → Open Anyway); on Windows, "More info" → "Run anyway".

LocalPilot uses [Ollama](https://ollama.com/download) to run models. If it is not installed, the app says so and links to the installer; it notices by itself once Ollama is running.

## Build it yourself

Requires [Rust](https://rustup.rs).

```
cargo run --release        # run
cargo test                 # unit tests
packaging/macos.sh         # macOS: dist/LocalPilot.app and a .dmg
```

Pushing a tag such as `v0.1.0` to GitHub runs `.github/workflows/release.yml`, which builds the Windows `.exe`, the macOS `.dmg` and the Linux archive and attaches them to a release.

End-to-end tests against a running Ollama (they download models):

```
LOCALPILOT_DATA=/tmp/lp-test cargo test -- --ignored --test-threads=1
```

## How the recommendation works

The catalog (`assets/catalog-snapshot.json`, refreshable in the app) is built from live Hugging Face metadata: file sizes, licence, release date and downloads for a hand-picked list of model families, plus popular recent releases from well-known GGUF publishers. A model qualifies if its file plus working memory fits the PC's budget (most of the RAM on Apple Silicon, the video memory on NVIDIA/AMD, about half the RAM on CPU-only machines). Among those, larger and newer models at Q4 quantisation or better rank highest. Speeds shown before installation are estimates from memory bandwidth, not measurements.

## Where things are

| Path | What |
|------|------|
| `src/hardware.rs` | Hardware scan and capability profile |
| `src/catalog.rs` | Catalog, Hugging Face refresh, recommender |
| `src/ollama.rs` | Client for the model runtime |
| `src/chat.rs` | Conversations and the answer pipeline |
| `src/knowledge.rs` | Document folders: reading, indexing, search |
| `src/openproject.rs` | OpenProject tools |
| `src/mail.rs` | Mailbox access, summaries, reply drafts, sending |
| `src/calendar.rs` | Events from a conversation, `.ics` export |
| `src/mac_calendar.rs`, `packaging/calendar-helper.swift` | Direct access to the Mac's calendars (EventKit) |
| `src/share.rs` | Sharing the AI on the local network (relay, access code, discovery) |
| `src/finetune.rs`, `assets/train.py` | Personas and LoRA training |
| `src/app.rs`, `src/ui/` | The window and its screens |

Your data (conversations, settings, indexes) lives in the per-user application data folder, shown under Settings.

## Known limits

- Mail: summarising and reply drafting are tested with a real model, but connecting to a real mailbox (IMAP/SMTP) has not been exercised. Microsoft 365 and Outlook.com are not supported (they require OAuth sign-in). Sent replies are not copied to the Sent folder unless the provider does it itself (Gmail does). There is no voice input yet.
- Shared AI: tested on one machine (access code, discovery, relayed chat); not yet across two computers. The connection is protected by the code but not encrypted, so use it on a trusted network.
- Calendar: direct access is Mac-only and has been compiled and checked up to the permission step, not yet run against a real calendar. On Windows and Linux, events go through an `.ics` file. There is no direct Google Calendar sign-in (it would need an app registered with Google); on a Mac, add the Google account to the Calendar app instead.
- Shared AI with many users: five simultaneous chats were tested on one machine. Each different model in use needs its own memory; when it runs out, requests queue.

- Training runs a Python script (PyTorch + PEFT, then llama.cpp's converter) and has not been run end to end; treat it as experimental.
- The OpenProject connector follows the documented API v3 but has not been tried against a live server.
- Hardware detection for AMD and Windows machines is written from documentation and untested on real hardware; NVIDIA detection relies on `nvidia-smi`.
- Scanned PDFs (images without text) are skipped; there is no OCR.
