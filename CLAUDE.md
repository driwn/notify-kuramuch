# Mister Kuramych

A desktop cat for the PCs of two copy centers (Windows 10/11, weak hardware). It shows customer messages nobody has answered yet: personal VK, VK community, Mail.ru. Rust, no UI framework, one exe. `README.md` (Russian) is for the owner, `docs/guide.html` (Russian, built into the exe) for employees who have never set up anything, open work is in `PLAN.md`.

## Commands

```
cargo build --release                          # target/release/kuramych.exe
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt
cargo test --release leak_blind -- --ignored --nocapture              # memory, up to 4 minutes; also leak_card, leak_asleep, leak_poll
cargo test --release speed -- --ignored --nocapture                   # cost of a frame
cargo test online -- --ignored                                        # real servers, no accounts needed
kuramych.exe --render out.bmp [scale]          # all moods with cards
kuramych.exe --render-motion out.bmp [scale]   # frames of every change of mood
kuramych.exe --render-fury out.bmp [scale]     # the run with fire
kuramych.exe --render-setup folder [scale]     # every page of the setup window
kuramych.exe --render-icon assets/kuramych.ico # the icon, from the cat's face
powershell -File docs/pictures.ps1             # redraws docs/img, then build again: the guide contains them
```

Look at the pictures after any change in `paint.rs`, `stage.rs` or `pages.rs`. The leak tests measure the whole process: run several at once only as separate processes.

Claude's commands run in Windows session 0: no visible windows, no toasts, no screenshots. What happens on the screen, only the owner can check. A cat already running in the same session makes a second one exit at once (mutex `KotikNotifier`) after asking the first to open its settings.

## Map

| File | What it does |
|---|---|
| `main.rs` | window, mouse, menu, timer, starts one thread per source |
| `inbox.rs` | cards, waiting time, mood, sounds, alerts to the owner; no Windows calls |
| `stage.rs` | motion between states, time-based; no Windows calls |
| `layout.rs` | where things are and what was clicked; no Windows calls |
| `canvas.rs` | Direct2D surface: shapes, text, one shared brush |
| `paint.rs` | the cat, the cards, the fire, the icon |
| `toasts.rs` | personal VK, through Windows notifications of the browser |
| `community.rs` | VK community, through the VK API; alerts to the owner |
| `mail.rs` | Mail.ru over IMAP |
| `worker.rs` | messages between the window and the threads, kinds of failures |
| `pages.rs` | setup window: texts, layout and drawing of its pages |
| `wizard.rs` | setup window: input, checks in the background, saving after each success |
| `tray.rs`, `guide.rs` | icon next to the clock; opens the guide |
| `browser.rs` | browser policies: notifications from VK only, and undo |
| `settings.rs`, `secrets.rs`, `registry.rs` | `%APPDATA%\Kotik`, DPAPI, registry |
| `http.rs`, `text.rs` | HTTPS POST; dates and mail headers |
| `render.rs`, `leak.rs` | pictures for developers; test helper |
| `build.rs`, `assets/` | puts the icon, manifest, version and the guide with its pictures into the exe |

A source thread sends `Event::Card` (personal: one new card) or `Event::Snapshot` (community, mail: everything that waits; what is missing has been answered). Never send a snapshot after a failure, or waiting customers would vanish. Threads end when the window drops their sender; events of old threads are ignored by the generation number of their source. New settings restart only the sources they change.

## Facts that cost time to find

- **Personal VK has no API.** VK does not give the `messages` right to new apps, hence the browser notifications. A notification does not say which site sent it, hence the policy that allows only VK.
- **An answer in the community** is an outgoing message with `admin_author_id`. Automatic greetings do not have it.
- **Mail.ru IMAP**: no IDLE; commands sent before the previous answer are ignored, so one at a time; the Sent folder is found through `XLIST`.
- **Versions are pinned** (`windows` 0.58, `schannel` 0.1.27). Newer ones need `dlltool` with an assembler, which the gnu toolchain without Visual Studio does not have. There is no resource compiler either: `build.rs` writes the object file with the resources itself.
- **An activation context left on inside a window procedure kills the program** (0xC015000F, no panic in the log). The manifest in the exe makes such contexts unnecessary, do not bring them back.
- **Mail.ru access type** must be «Полный доступ к Почте». Since 2026 some mailboxes get app passwords only with a paid Mail Space subscription.
- **VK links and labels in the setup and the guide** (`?act=tokens`, `settings?act=notify`) come from memory and search, not from the logged-in pages. See `PLAN.md`.
- **Direct2D runs in software mode**: about 4 MB against about 30 MB on the GPU. It fills about 4 MB of caches in steps at random moments and then stays under that ceiling, so growth in the first hour is not a leak. `leak.rs` has the measured limit.

## Rules

- Memory and CPU matter more than features: the PCs are weak. Measure after changes in drawing or polling.
- A false "answered" is the worst bug: the customer is lost silently. When in doubt, keep the card.
- The mailbox is read-only: `EXAMINE` and `BODY.PEEK` only. A test guards it.
- Names and texts of customers, passwords and keys never go to the log. Secrets are stored only through `secrets.rs`.
- A refusal (wrong password, wrong key) is `Fail::slow`: retrying often may lock the account.
- `restore` in `browser.rs` must keep undoing what `allow` does. Tests use a throwaway key under HKCU, never the real policies.
- Do not borrow the app (`with_app`) around a menu, a message box or anything with its own message loop.
- Text on the screen is Russian and says what to do. Code, comments and commits are in English.
