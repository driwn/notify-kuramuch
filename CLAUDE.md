# Mister Kuramych

A desktop cat for the PCs of two copy centers (Windows 10/11, weak hardware). It shows customer messages nobody has answered yet: personal VK, VK community, Mail.ru, Telegram, MAX. Rust, no UI framework, one exe. `README.md` (Russian) is for the owner; employees, who have never set up anything, have all their instructions on the help pages of the setup window; open work is in `PLAN.md`.

## Commands

```
cargo build --release                          # target/release/kuramych.exe
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt
cargo test --release leak_blind -- --ignored --nocapture              # memory, up to 4 minutes; also leak_card, leak_asleep, leak_family, leak_window, leak_size
cargo test --release speed -- --ignored --nocapture                   # cost of a frame
cargo test online -- --ignored                                        # real servers, no accounts needed
cargo test --release swaps -- --ignored --nocapture                   # a minute: real updates, a good, a broken and a crashing one; build the release first, no cat may be running
kuramych.exe --render out.bmp [scale]          # all moods with cards
kuramych.exe --render-motion out.bmp [scale]   # frames of every change of mood
kuramych.exe --render-fury out.bmp [scale]     # the run with fire
kuramych.exe --render-setup folder [scale]     # every page of the setup window
kuramych.exe --render-icon assets/kuramych.ico # the icon, from the cat's face
node tools/sprites.js [sheet.png]              # bakes assets/cat.bin from the owner's pictures; the sheet shows ten frames of every mood
powershell -File docs/pictures.ps1             # redraws docs/img for the README
python tools/where.py EXE 1A2B 3C4D             # function names for the addresses in an error report
```

Look at the pictures after any change in `paint.rs`, `stage.rs` or `pages.rs`. The leak tests measure the whole process: run several at once only as separate processes.

Claude's commands run in Windows session 0: no visible windows, no toasts, no screenshots. What happens on the screen, only the owner can check. A cat already running in the same session makes a second one exit at once (mutex `KotikNotifier`) after asking the first to open its settings.

## Map

| File | What it does |
|---|---|
| `main.rs` | window, mouse, menu, timer, starts one thread per source (VK and MAX live in `web.rs`, on the main thread) |
| `inbox.rs` | cards, waiting time, mood, sounds; no Windows calls |
| `stage.rs` | sliding cards (smooth) and the number of the cat's frame (5 a second); no Windows calls |
| `sprite.rs` | unpacks the frames of the current mood, scales them |
| `layout.rs` | where things are and what was clicked; no Windows calls |
| `canvas.rs` | Direct2D surface: shapes, ready pixels, text, one shared brush |
| `paint.rs` | the cat, the cards, the fire, the icon |
| `web.rs` | the cat's own hidden window with VK and MAX (WebView2): opens the pages, listens to what they receive, watches their health |
| `chats.rs` | which personal chats of VK and MAX wait for an answer; no Windows calls |
| `wire.rs` | unpacks the binary frames of MAX |
| `telegram.rs` | Telegram through a bot of the owner in Secretary (Business) Mode |
| `community.rs` | VK community, through the VK API |
| `mail.rs` | Mail.ru over IMAP |
| `worker.rs` | messages between the window and the threads, kinds of failures |
| `pages.rs` | setup window: texts, layout and drawing of its setup and help pages |
| `wizard.rs` | setup window: input, checks in the background, saving after each success |
| `tray.rs` | icon next to the clock |
| `notices.rs` | turns notifications of browsers and messengers in Windows off and on; undoes the browser policies of version 1.0 |
| `settings.rs`, `secrets.rs`, `registry.rs` | `%APPDATA%\Kotik`, DPAPI, registry |
| `http.rs`, `text.rs` | HTTPS; dates and mail headers |
| `crash.rs` | writes down why the program crashed, starts it again (`--guard`) |
| `update.rs` | asks GitHub for a new version, swaps the exe, brings the old one back if the new one fails |
| `browsers.rs` | the browsers of this PC, opens a card in the chosen one |
| `report.rs`, `clipboard.rs` | the error report an employee copies and sends |
| `render.rs`, `leak.rs` | pictures for developers; test helper |
| `build.rs`, `assets/` | puts the icon, manifest and version into the exe |

A source sends `Event::Snapshot`: everything that waits; what is missing has been answered. `Card::by_hand` marks cards whose answer cannot be seen: they leave on click. Never send a snapshot after a failure, or waiting customers would vanish. Threads end when the window drops their sender; events of old threads are ignored by the generation number of their source. New settings restart only the sources they change.

`web.rs` calls the engine only when neither the app nor its own state is borrowed: the engine may call back at once. `App::start` leaves VK and MAX in `App::pages`, `update_pages` hands them over. The data goes DevTools event → `web::arrived` → `Chats::vk` or `Chats::max` → snapshot. Waiting chats are saved encrypted in `vk-chats.txt` and `max-chats.txt`, the sign-in stays with the engine in `%LOCALAPPDATA%\Kotik\web`.

The cat starts a second process of the same exe, `--guard <pid>`, which only waits for its end (about 1.4 MB private, 0.1 MB in RAM). An exit code of 0xC… is a crash: the guard adds it to `crashes.txt` and starts the cat again, up to three crashes in ten minutes. After a deliberate close (menu, Alt+F4, end of the Windows session: `closing.txt`) it never does. The reason itself is written to `crash.txt` by the dying process, from a vectored handler or the panic hook.

An update: the button under the cat → `update::fetch` (size and SHA-256 from the GitHub API) → `install`: `X.new.exe --check` must answer 77, then `X.exe` becomes `X.old.exe`, the new one takes its name, and `X.old.exe --trial <pid> <exe> <version>` waits for the end of the old cat and starts the new one. If the new cat ends or does not remove `updating.txt` (after 20 s of running) within 90 s, the old exe takes its place again and the version goes to `update-refused.txt`. Meanwhile the guard starts nobody.

To read a report: check out the commit in its first line ("+" means there were uncommitted changes), build with symbols as `tools/where.py` says, and give it the numbers after `kuramych+`.

## Facts that cost time to find

- **Personal VK has no API.** VK does not give the `messages` right to new apps. Reading Windows notifications (version 1.0) lost messages: on the owner's Windows 10 Chrome passed none at all. Hence the own window.
- **Own window, seen on the owner's PC on 2026-12-27**: messages and answers of both sites arrive in a hidden window. `web.vk.me` has only chats and takes 228 MB hidden together with MAX; the ordinary VK opens the feed with videos after signing in, 700 to 900 MB. VK under a VPN stopped after its captcha.
- **VK data**: long poll `api.vk.me/ruim<id>`, updates `[10004, number in the chat, flags (2 = own), _, chat, time, text, _, attachments, …]`, an empty answer about every 25 s; the list of chats comes in `execute` as `conversation` + `message` (an array) with `out`; names in any object with `first_name`. The address of a chat, `web.vk.me/convo/<id>`, is a guess from the other versions of VK.
- **MAX data**: frames of `api.oneme.ru/websocket`, see `wire.rs`. Code 19 is the login (own id, chats), 128 a new message, 64 with kind 1 an answer sent from this page, 32 names, 1 a ping every 30 s, 288 waiting for the QR code. Dialogs have positive numbers, groups negative. Chat page: `web.max.ru/<id>`, from the code of the site.
- **Cards in an ordinary browser** open `vk.com/im?sel=<id>` and `web.max.ru/<id>`; the employee must be signed in there with the same account. Answers are still seen, because the own window stays signed in.
- **WebView2 opens no pages in session 0** (administrator, no desktop): there only the engine starts and the cat says that he cannot open the window. The pages can be checked only by the owner.
- **Clocks**: "older than the connection" is measured by times of the server, never by the clock of the PC.
- **Telegram bot**: Secretary Mode (formerly Business Mode) must be on in BotFather, then the owner adds the bot in «Автоматизация чатов», which hides in the profile: «Настройки» → «⋮» → «Изменить профиль» on a PC, «Аккаунт» on Android, «Изм.» on iPhone. The owner did not find it by the shorter path; it worked on 2026-12-27. Every update comes once and is kept by Telegram for a day, so waiting chats are saved (encrypted) in `telegram.txt`. The docs do not say outright that the owner's own messages reach the bot, hence `sees_answers`. After a quiet week update numbers may start lower, so the offset is dropped once everything is confirmed.
- **Telegram works in the shops only through a VPN or proxy.** WinHTTP uses the system proxy; a proxy set inside Telegram does not help the bot.
- **VK lists only the latest conversations.** One that falls off the list has not been answered, so `community.rs` keeps its card; the first request after a start asks for 200, the later ones for 50.
- **An answer in the community** is an outgoing message with `admin_author_id`. Automatic greetings do not have it.
- **Mail.ru IMAP**: no IDLE; commands sent before the previous answer are ignored, so one at a time; the Sent folder is found through `XLIST`.
- **Versions are pinned** (`windows` 0.58, `schannel` 0.1.27). Newer ones need `dlltool` with an assembler, which the gnu toolchain without Visual Studio does not have. There is no resource compiler either: `build.rs` writes the object file with the resources itself.
- **An activation context left on inside a window procedure kills the program** (0xC015000F, no panic in the log). The manifest in the exe makes such contexts unnecessary, do not bring them back.
- **Mail.ru access type** must be «Полный доступ к Почте». Since 2026 some mailboxes get app passwords only with a paid Mail Space subscription.
- **Labels and links of VK and Telegram in the setup** (`?act=tokens`, «Уведомления на рабочем столе») come from docs and search, not from the logged-in pages. See `PLAN.md`.
- **The size** is one factor on top of the scale of the screen, everything is laid out in units. A new size means a new `Painter`. `layout::fitting` never lets the window with all rows get higher than the screen.
- **The mouse cannot be moved in session 0**: tests of `main.rs` make it up, the window and the drawing in them are real.
- **Direct2D runs in software mode**: about 4 MB against about 30 MB on the GPU. It fills about 4 MB of caches in steps at random moments and then stays under that ceiling, so growth in the first hour is not a leak. `leak.rs` has the measured limit. In session 0 the cat takes 8 to 12 MB (10 MB with the setup window open since 1.1.0, 21 MB before), mail adds 2 MB, opening links 1.5 MB. On the owner's PC a report showed 36.7 MB after 21 minutes; not explained yet, see `PLAN.md`.

## Rules

- Memory and CPU matter more than features: the PCs are weak. Measure after changes in drawing or polling.
- A false "answered" is the worst bug: the customer is lost silently. When in doubt, keep the card. The same goes for a source that stops being watched: a password Windows cannot decrypt is kept as an empty one, so that the server refuses it and the cat says so.
- The own window only listens. Never click, type or send anything in VK or MAX for the employee, and never read the sign-in pages.
- The mailbox is read-only: `EXAMINE` and `BODY.PEEK` only. A test guards it.
- A release is found by the cats at once: tag `vX.Y.Z`, asset `kuramych.exe`, not a draft or prerelease. `--check` and `--trial` must keep working in every later version, or updates end there.
- The code is MIT, the pictures of the cat and the name are not (`LICENSE-ART.md`). A new crate goes into `THIRD-PARTY.md`.
- Commit before the release build that goes to the owner, or the report will not name the exact code.
- Names and texts of customers, passwords and keys never go to the log or the error report. Secrets are stored only through `secrets.rs`.
- A refusal (wrong password, wrong key) is `Fail::slow`: retrying often may lock the account.
- `restore` in `notices.rs` must keep undoing what version 1.0 did to the browsers, and `turn` only its own changes. Tests use a throwaway key under HKCU, never the real policies.
- Do not borrow the app (`with_app`) around a menu, a message box or anything with its own message loop.
- The cat is pixel art by the owner (`assets/новый курамыч`), animated at five frames a second at the owner's request. Moods without a picture (nervous, blind) are put together from the others in `tools/sprites.js`. So is the cat held by the scruff: the head of the angry picture with the eyes of the calm one, limbs drawn in code. His 14 frames are not a film: `Stage::frame` picks one of seven leans by how the hand moves, so he is redrawn about 30 times a second, but only while he is dragged.
- Text on the screen is Russian and says what to do. Code, comments and commits are in English.
