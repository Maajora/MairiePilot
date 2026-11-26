# MairiePilot

L'assistant IA des petites mairies, qui tourne entièrement sur leurs propres ordinateurs. MairiePilot est dérivé de LocalPilot et y ajoute :

- **Accueil** : la journée d'un coup d'œil (rendez-vous du jour, courriers à traiter, outils fréquents).
- **Agenda de la mairie** : vue semaine ou jour, agendas colorés (Conseil & élus, Accueil, État civil, Salles, Services techniques). Il est stocké sur le serveur de la mairie et partagé avec les postes connectés ; l'assistant le lit et le modifie après validation.
- **Outils de la mairie** : arrêtés, conseil municipal, salles, état civil, courriers, urbanisme, bulletin, archives. Chaque outil pose quelques questions puis prépare le document avec l'assistant, à partir des documents de la mairie, sans inventer de numéro ni de référence juridique.
- Une interface claire, en français par défaut, avec la police Atkinson Hyperlegible (licence OFL, `assets/fonts/`).

Les données (conversations, agenda, index des documents) restent dans le dossier de l'application, `MairiePilot`, distinct de celui de LocalPilot.

---


A private AI assistant that runs on your own computer. MairiePilot looks at your PC, recommends the open-weight model from Hugging Face that suits it, installs it, and gives you a chat window — plus your documents, OpenProject, and specialised personas.

Native desktop app for Windows, macOS and Linux, written in Rust (egui). No browser and no web server; nothing is hosted by the vendor. Available in English and French.

## What it does

- **This PC & models** — reads processor, memory, graphics card and disk, gives an AI score, and recommends a specific model in plain words: why it fits, how fast it answers, how many people can share it, and what it can do (reads documents, sees pictures, uses your calendar and tools, thinks step by step, writes code). Technical figures sit behind "Technical details". A getting-started guide walks a first-time user through installing the engine and a model. One click installs it; "Test speed" measures the real speed.
- **Chat** — conversations are saved locally; answers stream in with formatting. "Think longer" turns on step-by-step reasoning for models that support it.
- **Pictures, documents and calendar** — attach, drop or paste (Cmd/Ctrl+V, e.g. a screenshot, or files copied in Finder/Explorer) pictures and documents into the chat: PDF, Word, Excel, PowerPoint, OpenDocument, text and CSV files are read and placed in front of the question; pictures need a model that can see images. "Add to calendar" finds the events in the conversation — a photo of a timetable, a message with dates — lets you correct them, then adds them to your connected calendar or saves an `.ics` file.
- **Calendar** — the assistant reads your calendar and adds, moves or deletes events in chat, each change shown for approval first. Works with the Mac's calendars (every account set up in the Calendar app), with Outlook through the Microsoft sign-in, and with Google Calendar through the Google sign-in.
- **Mail** — sign in with Microsoft (Outlook, Microsoft 365) or Google (Gmail) in the browser, or connect any other mailbox with its address and password (IMAP/SMTP). The model summarises each message and flags the ones waiting for an answer. Type what the answer should say; it writes the reply; you read and edit it, and it is sent only when you press Send.
- **Documents & NAS** — add a folder (local, mapped network drive or `\\server\share`). PDF, Word, Excel, PowerPoint, OpenDocument, text, Markdown, CSV and HTML files are indexed on this PC and quoted in answers, with the file named.
- **Connections** — OpenProject: the assistant can list projects and work packages, and create work packages or comments after you approve each one. Also shows the address other apps can use to reach your local models.
- **Organisation** — a company makes one powerful computer its server (Connections → Organisation server). It runs the models for everyone and keeps the organisation's accounts and conversations in a SQLite database on that computer only. People sign in from their own PCs with a username and password; several can work at once, each with the model they choose.
- **Management** — administrators create, disable and delete accounts, reset passwords, see who is active, and can read the conversations of the organisation's accounts. Users are told so where they sign in. Mail, documents and pictures stay on each person's PC.
- **Personas & training** — give a model a role (a secretary template is included) with instructions and example exchanges; ready in seconds. Experimental: LoRA fine-tuning on your examples.

## Install

| System  | How |
|---------|-----|
| macOS   | Open `MairiePilot-…​.dmg`, drag MairiePilot to Applications, open it. |
| Windows | Unzip and double-click `MairiePilot.exe`. Nothing to install. |
| Linux   | Unpack the `.tar.gz` and run `./MairiePilot`. |

The builds are not signed with a paid developer certificate, so the first launch of a *downloaded* copy shows a warning: on macOS, right-click the app → Open (or System Settings → Privacy & Security → Open Anyway); on Windows, "More info" → "Run anyway".

MairiePilot uses [Ollama](https://ollama.com/download) to run models. If it is not installed, the app says so and links to the installer; it notices by itself once Ollama is running.

## Build it yourself

Requires [Rust](https://rustup.rs).

```
cargo run --release        # run
cargo test                 # unit tests
packaging/macos.sh         # macOS: dist/MairiePilot.app and a .dmg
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
| `src/oauth.rs`, `src/cloud.rs` | Sign-in with Microsoft and Google; Outlook, Gmail and their calendars |
| `src/calendar_tools.rs` | The assistant's calendar tools, for whichever calendar is connected |
| `src/org.rs` | Organisation accounts: the server's database and the calls PCs make to it |
| `src/share.rs` | The organisation server on the local network (sign-in, relay to the models, discovery) |
| `src/i18n.rs`, `src/i18n_fr.rs` | Interface languages; the French text |
| `src/finetune.rs`, `assets/train.py` | Personas and LoRA training |
| `src/app.rs`, `src/ui/` | The window and its screens |

Your data (conversations, settings, indexes) lives in the per-user application data folder, shown under Settings.

## Setting up sign-in with Microsoft and Google

Browser sign-in needs MairiePilot to be registered once with each provider (free). Once the registrations are built into the app, people only press "Sign in with Microsoft" or "Sign in with Google".

- **Release builds** read them from the repository's Actions settings: variables `LOCALPILOT_MICROSOFT_CLIENT_ID` and `LOCALPILOT_GOOGLE_CLIENT_ID`, secret `LOCALPILOT_GOOGLE_CLIENT_SECRET`.
- **Local builds** (`packaging/macos.sh`) read them from a `signin.env` file at the root of the project, which git ignores:
  ```
  LOCALPILOT_MICROSOFT_CLIENT_ID=…
  LOCALPILOT_GOOGLE_CLIENT_ID=…
  LOCALPILOT_GOOGLE_CLIENT_SECRET=…
  ```
- Without them, Settings → Sign-in setup walks through the registration and takes the identifiers by hand.

Company and school Microsoft 365 accounts often need their IT department to approve the app once ("Need admin approval"); Settings → Sign-in setup shows the link to send them. Google allows an unverified app only for the test users listed in its consent screen.

## Known limits

- Pasting pictures and copied files was checked on a Mac only (text, a screenshot and a copied file); on Windows and Linux it uses the same code but has not been run. It needs `vendor/egui-winit`, a copy of egui's window layer with one small change (see `vendor/egui-winit/LOCALPILOT.md`).
- The organisation server talks to the PCs over the local network without encryption. Use it on an office network or a VPN, not across the internet.
- Sign-in with Microsoft and Google, and the Outlook, Gmail and calendar connections behind it, are written against the providers' documented APIs. The registrations are accepted by both providers, but a full sign-in has not been run against a real account.
- Connecting to a real mailbox by address and password (IMAP/SMTP) has not been exercised either; summarising and reply drafting are tested with a real model. Replies sent that way are not copied to the Sent folder unless the provider does it itself.
- The organisation features were tested on one machine acting as both server and PC, not yet across separate computers.
- A person's conversations are copied to the server from the PC they are made on; signing in on a second PC does not bring them back.
- Direct access to the Mac's calendars has been checked up to the permission step, not yet run against a real calendar.
- Training runs a Python script (PyTorch + PEFT, then llama.cpp's converter) and has not been run end to end; treat it as experimental. It is not available from a PC signed in to a server.
- The OpenProject connector follows the documented API v3 but has not been tried against a live server.
- Hardware detection for AMD and Windows machines is written from documentation and untested on real hardware; NVIDIA detection relies on `nvidia-smi`.
- Persona templates and a few technical messages are in English only. There is no voice input.
- Scanned PDFs (images without text), old `.doc`/`.xls`/`.ppt` Office files from before 2007 (except `.xls` spreadsheets) and Apple Pages/Numbers files are not read; there is no OCR.
- Which models can see pictures is taken from their Hugging Face listing and is not checked model by model.
- Attaching documents has been tested by reading generated Word, PowerPoint and Excel files, not yet by asking a model about one in the window.
