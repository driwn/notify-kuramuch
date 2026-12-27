//! What the setup window says and how it looks. Every page is a short list of steps for people who
//! have never set up anything, the help pages answer their questions. No window handles here, only
//! the picture.
use crate::{
    browsers,
    canvas::{Canvas, Font, Rgb},
    inbox::{Pose, Source},
    layout::{Rect, CAT_H, CAT_W},
    paint::{Cat, EDGE, GREY, INK, PAPER, WARN},
    settings::Settings,
    stage::Stage,
};
use windows::{core::Result, Win32::Graphics::DirectWrite::*};

pub const WIDTH: f32 = 800.0;
pub const HEIGHT: f32 = 580.0;
const SIDE: f32 = 214.0;
const LEFT: f32 = SIDE + 26.0;
const RIGHT: f32 = WIDTH - 26.0;
const INDENT: f32 = 34.0;
const BUTTON_W: f32 = 172.0;
const ROW: f32 = 34.0;
/// He sits at the bottom of the left column.
pub const CAT_PLACE: Rect = Rect { x: (SIDE - CAT_W) / 2.0, y: HEIGHT - CAT_H - 10.0, w: CAT_W, h: CAT_H };
const NAV_Y: f32 = HEIGHT - 52.0;
const SPEECH: Rect = Rect { x: LEFT, y: NAV_Y - 74.0, w: RIGHT - LEFT, h: 60.0 };

const CREAM: Rgb = 0xFFF1DA;
const ACCENT: Rgb = 0xC2601A;
const ACCENT_DARK: Rgb = 0xA44E10;
const GOOD: Rgb = 0x2F7D36;
const GOOD_BACK: Rgb = 0xE8F4E4;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Start,
    Personal,
    Mail,
    Community,
    Telegram,
    Max,
    Done,
    HelpMoods,
    HelpCards,
    HelpPersonal,
    HelpMail,
    HelpCommunity,
    HelpTelegram,
    HelpMax,
    HelpTrouble,
}

impl Page {
    pub const SETUP: [Page; 7] = [Page::Start, Page::Personal, Page::Mail, Page::Community, Page::Telegram, Page::Max, Page::Done];
    pub const HELP: [Page; 8] = [
        Page::HelpMoods,
        Page::HelpCards,
        Page::HelpPersonal,
        Page::HelpMail,
        Page::HelpCommunity,
        Page::HelpTelegram,
        Page::HelpMax,
        Page::HelpTrouble,
    ];

    fn is_help(self) -> bool {
        Self::HELP.contains(&self)
    }

    /// The pages in the left column next to this one.
    fn list(self) -> &'static [Page] {
        if self.is_help() {
            &Self::HELP
        } else {
            &Self::SETUP
        }
    }

    fn label(self) -> &'static str {
        match self {
            Page::Start => "Начало",
            Page::Personal | Page::HelpPersonal => "Личка VK",
            Page::Mail | Page::HelpMail => "Почта Mail.ru",
            Page::Community | Page::HelpCommunity => "Сообщество VK",
            Page::Telegram | Page::HelpTelegram => "Telegram",
            Page::Max | Page::HelpMax => "MAX",
            Page::Done => "Итог",
            Page::HelpMoods => "Что я показываю",
            Page::HelpCards => "Карточки",
            Page::HelpTrouble => "Если не так",
        }
    }

    pub fn next(self, forward: bool) -> Page {
        let list = self.list();
        let i = list.iter().position(|p| *p == self).unwrap_or(0);
        list[if forward { (i + 1).min(list.len() - 1) } else { i.saturating_sub(1) }]
    }

    /// The help about this step.
    fn help(self) -> Page {
        match self {
            Page::Personal => Page::HelpPersonal,
            Page::Mail => Page::HelpMail,
            Page::Community => Page::HelpCommunity,
            Page::Telegram => Page::HelpTelegram,
            Page::Max => Page::HelpMax,
            _ => Page::HelpMoods,
        }
    }

    /// The step this help is about.
    fn step(self, s: &Settings) -> Page {
        match Self::SETUP.into_iter().find(|p| p.help() == self && self != Page::HelpMoods) {
            Some(p) => p,
            None if s.is_empty() => Page::Start,
            None => Page::Done,
        }
    }

    /// What the cat says until something happens.
    pub fn hint(self, s: &Settings) -> &'static str {
        match self {
            Page::Start => "Нажмите «Начать», и я всё покажу по шагам.",
            Page::Personal | Page::Max => "Входить нужно один раз. Потом я буду следить сам, даже когда окно спрятано.",
            Page::Mail => "Пароль для меня создаёт сама почта. Обычный пароль от ящика не подойдёт.",
            Page::Community => "Ключ длинный, набирать его не нужно: скопируйте и нажмите «Вставить».",
            Page::Telegram => "Telegram у нас открывается только с VPN. Он должен работать для всего компьютера, а не внутри Telegram.",
            Page::Done if s.is_empty() => "Следить пока не за чем. Выберите слева, что подключить.",
            Page::Done => "Я уже слежу. Настройки потом открываются правой кнопкой по мне или по значку у часов.",
            Page::HelpMoods => "Чем дольше ждёт заказчик, тем заметнее я себя веду.",
            Page::HelpCards => "Главное правило: увидели карточку, нажали, ответили.",
            Page::HelpTrouble => "Если над моей головой жёлтая карточка, прочитайте её: там написано, что случилось.",
            _ => "Ответы на частые вопросы. Чтобы подключить, нажмите «К настройке».",
        }
    }
}

/// Pages that are opened in the browser or copied as a link.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Link {
    MailPasswords,
    Keys,
    BotFather,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Act {
    Go(Page),
    Open(Link),
    Copy(Link),
    Paste(Field),
    /// Turns a source on and shows its page in the cat's own window.
    SignIn(Source),
    SignOut(Source),
    Window(Source),
    /// Asks in which browser the cards of this source open.
    Browser(Source),
    /// Notifications of Windows from browsers and messengers.
    Notices,
    /// Undoes what version 1.0 did to the browsers.
    FreeBrowsers,
    ConnectMail,
    DisconnectMail,
    ConnectCommunity,
    DisconnectCommunity,
    ConnectBot,
    DisconnectBot,
    Autostart,
    Sound,
    Smooth,
    /// Makes the cat and the cards one step larger or smaller.
    Size(bool),
    CopyReport,
    Close,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Field {
    Mail,
    MailPassword,
    Group,
    Key,
    BotKey,
}

impl Field {
    pub const COUNT: usize = 5;

    pub fn is_secret(self) -> bool {
        matches!(self, Field::MailPassword | Field::Key | Field::BotKey)
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Style {
    Head,
    Body,
    Small,
    Bold,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Face {
    /// The one to press now.
    Main,
    Plain,
    Link,
    Switch(bool),
    /// In the left column: (number, connected, open now).
    Step(usize, bool, bool),
}

pub enum Item {
    Text(Rect, String, Style),
    Number(Rect, usize),
    /// How the cat looks and what it means.
    Mood(Rect, Pose, &'static str, &'static str),
    /// Connected or not, with a title and details.
    Status(Rect, Option<bool>, String, String),
    Button(Rect, String, Act, Face),
    Edit(Rect, Field, &'static str),
}

/// On the yellow card a note says where to click, here there are buttons for that.
pub fn plain(note: &str) -> &str {
    note.split(". Нажмите сюда").next().unwrap_or(note)
}

/// Everything the pages depend on.
pub struct View<'a> {
    pub s: &'a Settings,
    pub notes: &'a [Option<String>; Source::COUNT],
    pub autostart: bool,
    /// Notifications of Windows from messengers are on.
    pub notices: bool,
    /// A browser still has the limits set by version 1.0.
    pub limited: bool,
    /// The largest size that fits the screen.
    pub largest: u32,
    pub typed: &'a [String; Field::COUNT],
    pub speech: &'a str,
    pub busy: bool,
}

pub struct Fonts {
    head: Font,
    body: Font,
    small: Font,
    bold: Font,
    button: Font,
}

impl Fonts {
    pub fn new(c: &Canvas) -> Result<Self> {
        let button = c.font(true, 13.5, false)?;
        unsafe {
            button.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
            button.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
        }
        Ok(Self {
            head: c.font(true, 23.0, false)?,
            body: c.font(false, 14.0, true)?,
            small: c.font(false, 12.0, true)?,
            bold: c.font(true, 14.0, true)?,
            button,
        })
    }

    fn of(&self, s: Style) -> &Font {
        match s {
            Style::Head => &self.head,
            Style::Body => &self.body,
            Style::Small => &self.small,
            Style::Bold => &self.bold,
        }
    }
}

struct Flow<'a> {
    y: f32,
    n: usize,
    items: Vec<Item>,
    height: &'a dyn Fn(&str, Style, f32) -> f32,
}

impl Flow<'_> {
    fn text(&mut self, s: &str, style: Style, gap: f32) {
        let r = Rect { x: LEFT, y: self.y, w: RIGHT - LEFT, h: (self.height)(s, style, RIGHT - LEFT) };
        self.y += r.h + gap;
        self.items.push(Item::Text(r, s.into(), style));
    }

    /// A question and the answer.
    fn answer(&mut self, question: &str, answer: &str) {
        self.text(question, Style::Bold, 1.0);
        self.text(answer, Style::Body, 10.0);
    }

    /// A numbered step, with what to press on the right. A link can also be copied.
    fn step(&mut self, s: &str, button: Option<(&str, Act)>) {
        self.n += 1;
        let (x, room) = (LEFT + INDENT, if button.is_some() { BUTTON_W + 16.0 } else { 0.0 });
        let w = RIGHT - x - room;
        let text = (self.height)(s, Style::Body, w);
        let link = match button {
            Some((_, Act::Open(link))) => Some(link),
            _ => None,
        };
        let press = if link.is_some() { ROW + 21.0 } else { ROW };
        let h = text.max(if button.is_some() { press } else { 24.0 });
        self.items.push(Item::Number(Rect { x: LEFT, y: self.y + (h - 24.0).min(8.0) / 2.0, w: 24.0, h: 24.0 }, self.n));
        self.items.push(Item::Text(Rect { x, y: self.y + if text < h { (h - text) / 2.0 } else { 0.0 }, w, h: text }, s.into(), Style::Body));
        if let Some((label, act)) = button {
            let r = Rect { x: RIGHT - BUTTON_W, y: self.y + (h - press) / 2.0, w: BUTTON_W, h: ROW };
            self.items.push(Item::Button(r, label.into(), act, Face::Plain));
            if let Some(link) = link {
                let r = Rect { y: r.y + ROW + 1.0, h: 20.0, ..r };
                self.items.push(Item::Button(r, "Скопировать ссылку".into(), Act::Copy(link), Face::Link));
            }
        }
        self.y += h + 12.0;
    }

    /// A field under the step it belongs to.
    fn edit(&mut self, field: Field, hint: &'static str, paste: bool) {
        self.y -= 4.0;
        let x = LEFT + if self.n > 0 { INDENT } else { 0.0 };
        let w = RIGHT - x - BUTTON_W - 16.0;
        self.items.push(Item::Edit(Rect { x, y: self.y, w, h: ROW }, field, hint));
        if paste {
            let r = Rect { x: RIGHT - BUTTON_W, y: self.y, w: BUTTON_W, h: ROW };
            self.items.push(Item::Button(r, "Вставить".into(), Act::Paste(field), Face::Plain));
        }
        self.y += ROW + 12.0;
    }

    fn button(&mut self, label: &str, act: Act, face: Face, w: f32) {
        let x = LEFT + if self.n > 0 { INDENT } else { 0.0 };
        self.items.push(Item::Button(Rect { x, y: self.y, w, h: ROW + 2.0 }, label.into(), act, face));
        self.y += ROW + 14.0;
    }

    fn status(&mut self, ok: Option<bool>, title: &str, text: &str) {
        self.items.push(Item::Status(Rect { x: LEFT, y: self.y, w: RIGHT - LEFT, h: 40.0 }, ok, title.into(), text.into()));
        self.y += 46.0;
    }

    fn size(&mut self, percent: u32) {
        const W: f32 = 92.0;
        let row = Rect { x: LEFT + 2.0, y: self.y, w: RIGHT - LEFT - 2.0 * W - 20.0, h: 28.0 };
        self.items.push(Item::Text(Rect { y: row.y + 4.0, h: 20.0, ..row }, format!("Размер кота и карточек: {percent}%"), Style::Body));
        for (i, (label, larger)) in [("Меньше", false), ("Больше", true)].into_iter().enumerate() {
            let r = Rect { x: RIGHT - (2 - i) as f32 * W - (1 - i) as f32 * 8.0, w: W, ..row };
            self.items.push(Item::Button(r, label.into(), Act::Size(larger), Face::Plain));
        }
        self.y += 30.0;
    }

    fn switch(&mut self, label: &str, act: Act, on: bool) {
        self.items.push(Item::Button(Rect { x: LEFT, y: self.y, w: RIGHT - LEFT, h: 28.0 }, label.into(), act, Face::Switch(on)));
        self.y += 30.0;
    }
}

/// Where a click on a card leads, and the button that changes it.
fn opens_in(s: &Settings, source: Source) -> (Option<String>, String) {
    let browser = browsers::find(&s.browsers[source as usize]).map(|b| b.name);
    let usual = if matches!(source, Source::Personal | Source::Max) { "моё окно" } else { "браузер Windows" };
    let label = format!("Открывать карточки: {} ▾", browser.as_deref().unwrap_or(usual));
    (browser, label)
}

fn connected(page: Page, s: &Settings) -> bool {
    match page {
        Page::Start => !s.is_empty(),
        Page::Personal => s.personal.on && s.personal.proven,
        Page::Mail => s.mail.is_some(),
        Page::Community => s.community.is_some(),
        Page::Telegram => s.bot.is_some(),
        Page::Max => s.max.on && s.max.proven,
        _ => false,
    }
}

const UNTESTED: &str = ", входа ещё не было";

pub fn build(page: Page, v: &View, c: &Canvas, fonts: &Fonts) -> Vec<Item> {
    let s = v.s;
    let height = |t: &str, style: Style, w: f32| c.measure(t, fonts.of(style), w).map_or(20.0, |m| m.1);
    let mut f = Flow { y: 24.0, n: 0, items: Vec::new(), height: &height };
    for (i, p) in page.list().iter().enumerate() {
        let r = Rect { x: 14.0, y: 64.0 + i as f32 * 42.0, w: SIDE - 28.0, h: 36.0 };
        f.items.push(Item::Button(r, p.label().into(), Act::Go(*p), Face::Step(i + 1, connected(*p, s), *p == page)));
    }
    let done = connected(page, s);
    match page {
        Page::Start => {
            f.text("Здравствуйте! Я Мистер Курамыч", Style::Head, 14.0);
            f.text(
                "Я сижу на экране и показываю сообщения заказчиков, на которые ещё не ответили. Чем дольше человек ждёт, тем сильнее я волнуюсь.",
                Style::Body,
                12.0,
            );
            f.text("Сейчас вместе меня настроим. Я буду сам открывать нужные страницы, а вы нажимайте то, что написано. Что не нужно, пропускайте: вернуться можно в любой момент.", Style::Body, 18.0);
            f.text("Что приготовить", Style::Bold, 6.0);
            for line in [
                "•  Телефон: на него могут прийти коды подтверждения.",
                "•  Аккаунты VK и MAX, куда пишут заказчики.",
                "•  Почту Mail.ru. К ней должен быть привязан телефон.",
                "•  Права администратора в сообществе VK. Если их нет, позовите владельца.",
                "•  Программу Telegram, если заказчики пишут туда.",
            ] {
                f.text(line, Style::Body, 4.0);
            }
            f.y += 12.0;
            f.button("Как мной пользоваться", Act::Go(Page::HelpMoods), Face::Plain, 210.0);
        }
        Page::Personal | Page::Max if done => {
            let (source, name) = if page == Page::Max { (Source::Max, "MAX") } else { (Source::Personal, "Личка VK") };
            f.text(name, Style::Head, 18.0);
            match &v.notes[source as usize] {
                Some(note) => f.status(Some(false), "Не вижу", plain(note)),
                None => f.status(Some(true), "Подключено", "Вижу сообщения"),
            }
            f.y += 8.0;
            let (browser, label) = opens_in(s, source);
            let place =
                browser.map_or("моё окно с этим чатом".into(), |b| format!("этот чат в {b}. Там нужен вход в тот же аккаунт"));
            f.text(&format!("Попросите кого-нибудь написать вам: появится карточка. Нажмите на неё, откроется {place}. Ответьте там или с телефона, и карточка уйдёт сама."), Style::Body, 12.0);
            f.text("Группы, каналы и рассылки я не показываю.", Style::Body, 18.0);
            f.button(&label, Act::Browser(source), Face::Plain, 400.0);
            f.button("Открыть моё окно", Act::Window(source), Face::Plain, 210.0);
            f.button("Отключить", Act::SignOut(source), Face::Plain, 210.0);
        }
        Page::Personal => {
            f.text("Личка VK", Style::Head, 14.0);
            f.text("У меня есть своё окно с VK. Обычно оно спрятано, и браузер держать открытым больше не нужно.", Style::Body, 16.0);
            f.step("Нажмите «Войти в VK». Откроется моё окно с сайтом VK.", Some(("Войти в VK", Act::SignIn(Source::Personal))));
            f.step("Войдите в аккаунт, куда пишут заказчики: телефоном или QR‑кодом. Если VK пришлёт код, он придёт на телефон.", None);
            f.step("Когда войдёте, окно спрячется само, а здесь появится зелёная галочка.", None);
        }
        Page::Mail if done => {
            f.text("Почта Mail.ru", Style::Head, 18.0);
            f.status(Some(true), "Подключена", s.mail.as_ref().map_or("", |m| &m.address));
            f.y += 8.0;
            f.text(
                "Новые письма заказчиков появятся карточками. Когда на письмо ответят, карточка уйдёт сама. Рекламные рассылки я не показываю.",
                Style::Body,
                18.0,
            );
            f.button(&opens_in(s, Source::Mail).1, Act::Browser(Source::Mail), Face::Plain, 400.0);
            f.button("Отключить почту", Act::DisconnectMail, Face::Plain, 180.0);
        }
        Page::Mail => {
            f.text("Почта Mail.ru", Style::Head, 14.0);
            f.step("Впишите адрес почты, на которую пишут заказчики.", None);
            f.edit(Field::Mail, "например, kopi@mail.ru", false);
            f.step(
                "Откройте страницу паролей. Там нажмите «Создать», назовите пароль «Кот» и нажмите «Продолжить».",
                Some(("Открыть Mail.ru", Act::Open(Link::MailPasswords))),
            );
            f.step(
                "Когда спросят тип доступа, выберите «Полный доступ к Почте» (это IMAP) и снова «Продолжить». «Только отправка» не подойдёт.",
                None,
            );
            f.step("Скопируйте пароль, который покажет Mail.ru, и вставьте сюда.", None);
            f.edit(Field::MailPassword, "пароль от Mail.ru для кота", true);
            f.button("Подключить почту", Act::ConnectMail, Face::Main, 190.0);
        }
        Page::Community if done => {
            f.text("Сообщество VK", Style::Head, 18.0);
            let name = s.community.as_ref().map_or("", |c| c.name.as_str());
            f.status(Some(true), "Подключено", if name.is_empty() { "Слежу за сообщениями сообщества" } else { name });
            f.y += 8.0;
            f.text("Сообщения заказчиков появятся карточками. Когда сотрудник ответит, карточка уйдёт сама. Автоматическое приветствие ответом не считается.", Style::Body, 18.0);
            f.button(&opens_in(s, Source::Community).1, Act::Browser(Source::Community), Face::Plain, 400.0);
            f.button("Отключить сообщество", Act::DisconnectCommunity, Face::Plain, 210.0);
        }
        Page::Community => {
            f.text("Сообщество VK", Style::Head, 14.0);
            f.step("Впишите ссылку на ваше сообщество (группу).", None);
            f.edit(Field::Group, "например, vk.com/kopicentr", false);
            f.step(
                "Откройте страницу ключей и нажмите «Создать ключ». Если она не открылась: сообщество → «Управление» → «Работа с API».",
                Some(("Открыть VK", Act::Open(Link::Keys))),
            );
            f.step("Поставьте галочку про доступ к сообщениям сообщества, нажмите «Создать» и подтвердите.", None);
            f.step("Скопируйте ключ и вставьте сюда.", None);
            f.edit(Field::Key, "ключ доступа", true);
            f.button("Подключить сообщество", Act::ConnectCommunity, Face::Main, 220.0);
        }
        Page::Telegram if s.bot.is_some() => {
            f.text("Telegram", Style::Head, 18.0);
            let bot = s.bot.as_ref().map_or(String::new(), |b| format!("Через бота @{}", b.bot));
            match &v.notes[Source::Telegram as usize] {
                Some(note) => f.status(Some(false), "Не вижу", note),
                None => f.status(Some(true), "Подключён", &bot),
            }
            f.y += 8.0;
            f.text("Попросите кого-нибудь написать вам в Telegram. Карточка появится за несколько секунд. Потом ответьте: если карточка ушла сама, всё работает.", Style::Body, 12.0);
            f.text("Если после ответа карточка осталась, нажмите на неё, и она уйдёт.", Style::Body, 12.0);
            f.text(
                "Мешают окошки самого Telegram? Откройте в нём «Настройки» → «Уведомления и звуки» и выключите «Уведомления на рабочем столе».",
                Style::Body,
                18.0,
            );
            f.button("Отключить бота", Act::DisconnectBot, Face::Plain, 180.0);
        }
        Page::Telegram => {
            f.text("Telegram", Style::Head, 12.0);
            f.step(
                "Откройте в Telegram бота BotFather и отправьте ему /newbot. Придумайте имя и адрес нового бота.",
                Some(("Открыть BotFather", Act::Open(Link::BotFather))),
            );
            f.step("Отправьте /mybots, выберите своего бота, потом «Bot Settings» → «Secretary Mode» и включите.", None);
            f.step("В Telegram: «Настройки» → три точки вверху → «Изменить профиль» → «Автоматизация чатов». Впишите адрес бота и добавьте. Право отвечать давать не нужно.", None);
            f.step("Скопируйте ключ, который прислал BotFather, и вставьте сюда.", None);
            f.edit(Field::BotKey, "ключ бота, например 123456:ABC…", true);
            f.button("Подключить бота", Act::ConnectBot, Face::Main, 190.0);
        }
        Page::Max => {
            f.text("MAX", Style::Head, 14.0);
            f.text("У меня есть своё окно с MAX. Обычно оно спрятано, а программа MAX для меня не нужна.", Style::Body, 16.0);
            f.step("Нажмите «Войти в MAX». Откроется моё окно с сайтом MAX.", Some(("Войти в MAX", Act::SignIn(Source::Max))));
            f.step("Войдите в аккаунт, куда пишут заказчики: наведите на QR‑код телефон, где открыт MAX, или введите номер.", None);
            f.step("Когда войдёте, окно спрячется само, а здесь появится зелёная галочка.", None);
        }
        Page::Done => {
            f.text(if s.is_empty() { "Пока ничего не подключено" } else { "Как я слежу" }, Style::Head, 10.0);
            let window = |w: crate::settings::Watched| format!("В своём окне{}", if w.proven { "" } else { UNTESTED });
            let mut row = |title: &str, on: bool, source: Source, good: String| match (on, v.notes[source as usize].as_deref()) {
                (false, _) => f.status(None, title, "Не слежу"),
                (true, Some(note)) => f.status(Some(false), title, plain(note)),
                (true, None) => f.status((!good.ends_with(UNTESTED)).then_some(true), title, &good),
            };
            row("Личка VK", s.personal.on, Source::Personal, window(s.personal));
            row("Почта Mail.ru", s.mail.is_some(), Source::Mail, s.mail.as_ref().map_or(String::new(), |m| m.address.clone()));
            row("Сообщество VK", s.community.is_some(), Source::Community, s.community.as_ref().map_or(String::new(), |c| c.name.clone()));
            row("Telegram", s.bot.is_some(), Source::Telegram, s.bot.as_ref().map_or(String::new(), |b| format!("Через бота @{}", b.bot)));
            row("MAX", s.max.on, Source::Max, window(s.max));
            f.y += 6.0;
            f.switch("Запускать меня вместе с Windows (не выключайте)", Act::Autostart, v.autostart);
            f.switch("Звук, когда приходит сообщение", Act::Sound, s.sound);
            f.switch("Плавная анимация (выключите, если компьютер тормозит)", Act::Smooth, s.smooth);
            f.switch("Уведомления Windows от браузеров, Telegram и MAX (лучше выключить)", Act::Notices, v.notices);
            f.size(s.size.min(v.largest));
        }
        Page::HelpMoods => {
            f.text("Что я показываю", Style::Head, 16.0);
            let moods = [
                (Pose::Sleep, "Сплю", "Всем ответили, можно спокойно работать"),
                (Pose::Awake, "Проснулся", "Пришло новое сообщение"),
                (Pose::Nervous, "Нервничаю", "Ждут больше 3 минут, раз в минуту звучит сигнал"),
                (Pose::Angry, "Злюсь", "Ждут больше 10 минут"),
                (Pose::Fury, "Бегаю и горю", "Ждут больше 15 минут. Ответьте немедленно!"),
                (Pose::Blind, "Закрыл глаза", "Чего-то не вижу. Прочитайте жёлтую карточку"),
            ];
            for (i, (pose, title, text)) in moods.into_iter().enumerate() {
                let (w, h) = ((RIGHT - LEFT - 16.0) / 2.0, 92.0);
                f.items.push(Item::Mood(
                    Rect { x: LEFT + (i % 2) as f32 * (w + 16.0), y: f.y + (i / 2) as f32 * (h + 8.0), w, h },
                    pose,
                    title,
                    text,
                ));
            }
            f.y += 3.0 * 100.0 + 4.0;
            f.text("Значок у часов показывает то же самое. Красная точка: кто-то ждёт. Если значка не видно, нажмите стрелочку «^» рядом с часами и перетащите его к часам.", Style::Body, 0.0);
        }
        Page::HelpCards => {
            f.text("Карточки", Style::Head, 12.0);
            f.answer("Нажмите на карточку", "Откроется переписка или почта. Там и ответьте.");
            f.answer("Когда карточка уйдёт?", "Сама, как только вы ответите: в моём окне, в браузере или с телефона. Просто прочитать мало.");
            f.answer(
                "Карточка ушла от нажатия?",
                "Так бывает в Telegram, пока я не увидел вашего первого ответа. Сразу ответьте, иначе заказчик потеряется.",
            );
            f.answer("Крестик", "Убирает карточку насовсем, даже если не ответили. Нажимайте, только когда отвечать не нужно.");
            f.answer("Каждое утро", "Загляните в VK, MAX и Telegram сами: если ночью написали многие, я мог увидеть не всех.");
            f.answer("Кот мешает или плохо видно?", "Перетащите его мышкой за шкирку. Размер меняется правой кнопкой по мне: «Размер».");
        }
        Page::HelpPersonal => {
            f.text("Личка VK", Style::Head, 12.0);
            f.answer(
                "Это безопасно?",
                "Да. Это обычный сайт VK внутри моего окна. Пароль вводите вы сами, я его не вижу. Я только смотрю, кто написал и ответили ли ему.",
            );
            f.answer("VK снова и снова просит проверку", "Выключите VPN, войдите, потом включите снова. Входить каждый раз не придётся.");
            f.answer("Нужно сменить аккаунт", "Нажмите «Открыть моё окно» и выйдите из VK там. Потом войдите в другой аккаунт.");
            f.answer("Окно не нужно?", "Закройте его крестиком: оно только спрячется, а я продолжу следить.");
            f.answer(
                "Хочу отвечать в обычном браузере",
                "Шаг «Личка VK» → «Открывать карточки», выберите браузер. Там должен быть вход в тот же аккаунт.",
            );
            f.answer("Сообщения сообщества", "Их я показываю отдельно, страница «Сообщество VK».");
        }
        Page::HelpMail => {
            f.text("Почта Mail.ru", Style::Head, 12.0);
            f.answer("Зачем отдельный пароль?", "Так безопаснее: его можно удалить в любой момент, и сам ящик не пострадает.");
            f.answer(
                "Страница паролей не открылась",
                "Зайдите в почту: «Настройки» → «Все настройки» → «Безопасность» → «Пароли для внешних приложений».",
            );
            f.answer("Какой протокол выбрать?", "«Полный доступ к Почте». Если в списке названия протоколов, нужен IMAP.");
            f.answer(
                "Mail.ru просит купить подписку Mail Space",
                "С 2026 года некоторым ящикам пароль дают только с ней. Ничего не покупайте сами, сообщите владельцу.",
            );
            f.answer("Письмо пришло, а карточки нет", "Посмотрите папку «Спам», её я не проверяю. Рекламные рассылки я тоже не показываю.");
        }
        Page::HelpCommunity => {
            f.text("Сообщество VK", Style::Head, 12.0);
            f.answer("Кто может подключить?", "Администратор сообщества. Если у вас нет прав, позовите владельца.");
            f.answer(
                "Какую галочку поставить?",
                "Ту, где написано про сообщения сообщества. Остальные не нужны. Если VK попросит код, он придёт на телефон.",
            );
            f.answer(
                "«У ключа нет права на сообщения»",
                "Создайте новый ключ с этой галочкой. Проверьте, что в управлении сообществом включены сообщения.",
            );
            f.answer("«VK не принял ключ»", "Ключ удалили или скопировали не целиком. Создайте новый.");
            f.answer(
                "Можно ли кому-то отправить ключ?",
                "Нет. Ключи и пароли никому не пересылайте и не фотографируйте. Я храню их зашифрованными на этом компьютере.",
            );
        }
        Page::HelpTelegram => {
            f.text("Telegram", Style::Head, 10.0);
            f.answer(
                "Нет пункта «Автоматизация чатов»",
                "Обновите Telegram. Или добавьте бота с телефона, это делают один раз. Android: «Настройки» → «Аккаунт». iPhone: «Настройки» → «Изм.».",
            );
            f.answer(
                "Как создать бота?",
                "На /newbot BotFather спросит имя, потом адрес: он должен кончаться на bot. В ответ придёт ключ. Для каждой точки нужен свой бот.",
            );
            f.answer("Бот увидит личные чаты?", "Только те, что вы разрешите. В «Автоматизации чатов» можно исключить любые.");
            f.answer("«Нет связи с Telegram»", "Включите VPN для всего компьютера. Прокси внутри самого Telegram мне не поможет.");
            f.answer("Мешают окошки Telegram", "В Telegram: «Настройки» → «Уведомления и звуки», выключите «Уведомления на рабочем столе».");
        }
        Page::HelpMax => {
            f.text("MAX", Style::Head, 12.0);
            f.answer(
                "Нужна ли программа MAX?",
                "Мне нет: у меня своё окно. Если она стоит и мешает своими окошками, выключите в ней уведомления или закройте её.",
            );
            f.answer(
                "Как войти по QR‑коду?",
                "На телефоне откройте MAX, найдите в настройках устройства и вход по QR‑коду и наведите камеру на моё окно.",
            );
            f.answer("Нужно сменить аккаунт", "Нажмите «Открыть моё окно» и выйдите из MAX там. Потом войдите в другой аккаунт.");
            f.answer("«Нужно войти в MAX»", "Так бывает, если на телефоне завершили все сеансы. Нажмите на жёлтую карточку и войдите снова.");
        }
        Page::HelpTrouble => {
            f.text("Если что-то не так", Style::Head, 12.0);
            f.answer(
                "Кота нет на экране",
                "Щёлкните правой кнопкой по значку у часов и выберите «Вернуть кота в угол экрана». Если значка нет, запустите kuramych.exe ещё раз.",
            );
            f.answer(
                "«Нужна программа Microsoft»",
                "На старых Windows 10 её может не быть. Нажмите на жёлтую карточку, запустите скачанный файл и подождите минуту.",
            );
            f.answer("«Нет связи»", "Проверьте интернет. Я сам попробую ещё раз.");
            f.answer("Кнопка «Обновить» под котом", "Вышла новая версия. Нажмите: я сам её скачаю и вернусь через полминуты.");
            f.answer(
                "Ничего не помогло",
                "Нажмите кнопку и вставьте отчёт в сообщение владельцу: Ctrl и V одновременно. Паролей и переписки в нём нет.",
            );
            f.button("Скопировать отчёт об ошибке", Act::CopyReport, Face::Plain, 260.0);
            if v.limited {
                // Next to the other one, there is no room below.
                f.y -= ROW + 14.0;
                let r = Rect { x: LEFT + 272.0, y: f.y, w: RIGHT - LEFT - 272.0, h: ROW + 2.0 };
                f.items.push(Item::Button(r, "Вернуть браузеру уведомления".into(), Act::FreeBrowsers, Face::Plain));
            }
        }
    }

    let mut nav = |x: f32, w: f32, label: &str, act: Act, face: Face| {
        f.items.push(Item::Button(Rect { x, y: NAV_Y, w, h: 38.0 }, label.into(), act, face));
    };
    let (next, last) = (Act::Go(page.next(true)), page.next(true) == page);
    match page {
        _ if page.is_help() => {
            nav(LEFT, 130.0, "К настройке", Act::Go(page.step(s)), Face::Plain);
            let (label, act) = if last { ("Закрыть", Act::Close) } else { ("Дальше", next) };
            nav(RIGHT - 150.0, 150.0, label, act, Face::Main);
        }
        Page::Start => nav(RIGHT - 150.0, 150.0, "Начать", next, Face::Main),
        _ => {
            nav(LEFT, 110.0, "Назад", Act::Go(page.next(false)), Face::Plain);
            nav(LEFT + 122.0, 130.0, "Помощь", Act::Go(page.help()), Face::Plain);
            match page {
                Page::Done => nav(RIGHT - 150.0, 150.0, "Готово", Act::Close, Face::Main),
                _ if done => nav(RIGHT - 150.0, 150.0, "Дальше", next, Face::Main),
                _ => nav(RIGHT - 150.0, 150.0, "Пропустить", next, Face::Plain),
            }
        }
    }
    f.items
}

/// How a button is held at the moment.
#[derive(Clone, Copy, Default)]
pub struct Touch {
    pub hover: bool,
    pub pressed: bool,
    pub focus: bool,
    pub off: bool,
}

fn tick(c: &Canvas, x: f32, y: f32, color: Rgb) -> Result<()> {
    c.line((x - 4.5, y + 0.5), (x - 1.0, y + 4.0), 2.2, color)?;
    c.line((x - 1.0, y + 4.0), (x + 5.0, y - 3.5), 2.2, color)
}

pub fn button(c: &Canvas, fonts: &Fonts, r: &Rect, label: &str, face: Face, t: Touch) -> Result<()> {
    c.fill(r, 0.0, if r.x < SIDE { CREAM } else { PAPER })?;
    let inner = Rect { x: r.x + 1.0, y: r.y + 1.0, w: r.w - 2.0, h: r.h - 2.0 };
    let at = |x: f32| Rect { x: r.x + x, y: r.y + r.h / 2.0 - 10.0, w: r.w - x, h: 22.0 };
    if t.off {
        c.alpha.set(0.45);
    }
    match face {
        Face::Main => {
            c.fill(&inner, 9.0, if t.pressed || t.hover { ACCENT_DARK } else { ACCENT })?;
            c.text(label, &fonts.button, *r, 0xFFFFFF)?;
        }
        Face::Plain => {
            c.panel(&inner, 9.0, if t.pressed || t.hover { CREAM } else { 0xFFFFFF }, if t.hover { ACCENT } else { 0xC9BDAE }, 1.0)?;
            c.text(label, &fonts.button, *r, INK)?;
        }
        Face::Link => c.text(label, &fonts.button, *r, if t.hover { ACCENT_DARK } else { ACCENT })?,
        Face::Switch(on) => {
            let (y, knob) = (r.y + r.h / 2.0, r.x + if on { 29.0 } else { 13.0 });
            c.fill(&Rect { x: r.x + 2.0, y: y - 10.0, w: 38.0, h: 20.0 }, 10.0, if on { GOOD } else { 0xBDB3A8 })?;
            c.oval(knob, y, 7.5, 7.5, 0xFFFFFF)?;
            c.text(label, &fonts.body, at(50.0), if t.hover { ACCENT_DARK } else { INK })?;
        }
        Face::Step(n, done, open) => {
            if open || t.hover {
                c.fill(&inner, 9.0, if open { 0xFFFFFF } else { 0xFFE6C2 })?;
            }
            let (x, y) = (r.x + 22.0, r.y + r.h / 2.0);
            c.oval(
                x,
                y,
                11.5,
                11.5,
                if done {
                    GOOD
                } else if open {
                    ACCENT
                } else {
                    0xCDBFA9
                },
            )?;
            if done {
                tick(c, x, y, 0xFFFFFF)?;
            } else {
                c.text(&n.to_string(), &fonts.button, Rect { x: x - 12.0, y: y - 13.0, w: 24.0, h: 24.0 }, 0xFFFFFF)?;
            }
            c.text(label, if open { &fonts.bold } else { &fonts.body }, at(42.0), INK)?;
        }
    }
    c.alpha.set(1.0);
    if t.focus {
        let ring = Rect { x: r.x + 1.5, y: r.y + 1.5, w: r.w - 3.0, h: r.h - 3.0 };
        c.outline(&ring, 9.0, INK, 1.6)?;
    }
    Ok(())
}

/// The place of the cat, redrawn on every frame.
pub fn cat(c: &Canvas, stage: &Stage) -> Result<()> {
    c.fill(&CAT_PLACE, 0.0, CREAM)?;
    Cat { p: c, s: stage, x: CAT_PLACE.x, y: CAT_PLACE.y }.draw()
}

/// The whole window, together with the text of its fields, so that it can be saved as a picture.
pub fn paint(c: &Canvas, fonts: &Fonts, items: &[Item], v: &View, stage: &Stage, focus: Option<Field>) -> Result<()> {
    c.fill(&Rect { x: 0.0, y: 0.0, w: WIDTH, h: HEIGHT }, 0.0, PAPER)?;
    c.fill(&Rect { x: 0.0, y: 0.0, w: SIDE, h: HEIGHT }, 0.0, CREAM)?;
    let help = items.iter().any(|i| matches!(i, Item::Button(_, _, Act::Go(Page::HelpTrouble), Face::Step(..))));
    c.text(if help { "Помощь" } else { "Мистер Курамыч" }, &fonts.bold, Rect { x: 24.0, y: 28.0, w: SIDE - 30.0, h: 24.0 }, INK)?;
    for item in items {
        match item {
            Item::Text(r, s, style) => c.text(s, fonts.of(*style), Rect { h: r.h + 2.0, ..*r }, if *style == Style::Small { GREY } else { INK })?,
            Item::Number(r, n) => {
                c.oval(r.x + 12.0, r.y + 12.0, 12.0, 12.0, CREAM)?;
                c.text(&n.to_string(), &fonts.button, Rect { y: r.y - 1.0, ..*r }, ACCENT_DARK)?;
            }
            Item::Mood(r, pose, title, text) => {
                c.panel(r, 10.0, 0xFFFFFF, EDGE, 1.0)?;
                let mut s = Stage::default();
                s.advance(0.0, &[], None, *pose);
                c.sized(0.7, r.x + 2.0, r.y + (r.h - CAT_H * 0.7) / 2.0, || Cat { p: c, s: &s, x: 0.0, y: 0.0 }.still())?;
                let at = Rect { x: r.x + 96.0, y: r.y + 10.0, w: r.w - 102.0, h: 22.0 };
                c.text(title, &fonts.bold, at, INK)?;
                c.text(text, &fonts.small, Rect { y: at.y + 21.0, h: r.h - 33.0, ..at }, INK)?;
            }
            Item::Status(r, ok, title, text) => {
                let (back, mark) = match ok {
                    Some(true) => (GOOD_BACK, GOOD),
                    Some(false) => (WARN, ACCENT),
                    None => (0xF4F0EA, 0xB5AA9D),
                };
                c.fill(r, 9.0, back)?;
                let (x, y) = (r.x + 22.0, r.y + r.h / 2.0);
                c.oval(x, y, 10.5, 10.5, mark)?;
                match ok {
                    Some(true) => tick(c, x, y, 0xFFFFFF)?,
                    Some(false) => c.text("!", &fonts.button, Rect { x: x - 10.0, y: y - 11.0, w: 20.0, h: 20.0 }, 0xFFFFFF)?,
                    None => c.line((x - 4.0, y), (x + 4.0, y), 2.2, 0xFFFFFF)?,
                }
                c.text(title, &fonts.bold, Rect { x: r.x + 44.0, y: y - 10.0, w: 130.0, h: 22.0 }, INK)?;
                c.text(text, &fonts.body, Rect { x: r.x + 178.0, y: y - 10.0, w: r.w - 188.0, h: 22.0 }, INK)?;
            }
            Item::Button(r, label, act, face) => {
                button(c, fonts, r, label, *face, Touch { off: v.busy && !matches!(act, Act::Go(_)), ..Default::default() })?
            }
            Item::Edit(r, field, hint) => {
                let active = focus == Some(*field);
                c.panel(r, 8.0, 0xFFFFFF, if active { ACCENT } else { 0xC9BDAE }, if active { 2.0 } else { 1.0 })?;
                let typed = &v.typed[*field as usize];
                let shown = if field.is_secret() { "•".repeat(typed.chars().count().min(40)) } else { typed.clone() };
                let (text, color) = if shown.is_empty() { (*hint, GREY) } else { (shown.as_str(), INK) };
                c.text(text, &fonts.body, Rect { x: r.x + 12.0, y: r.y + 7.0, w: r.w - 24.0, h: 22.0 }, color)?;
            }
        }
    }
    // What he says, with a tail pointing at him.
    c.shape(&[(SPEECH.x + 4.0, SPEECH.y + 26.0), (SPEECH.x + 4.0, SPEECH.y + 46.0), (SPEECH.x - 16.0, SPEECH.y + 46.0)], 2.0, EDGE)?;
    c.panel(&SPEECH, 14.0, 0xFFFFFF, EDGE, 1.5)?;
    c.shape(&[(SPEECH.x + 5.0, SPEECH.y + 28.0), (SPEECH.x + 5.0, SPEECH.y + 44.0), (SPEECH.x - 10.0, SPEECH.y + 44.5)], 1.0, 0xFFFFFF)?;
    let h = c.measure(v.speech, &fonts.body, SPEECH.w - 36.0)?.1.min(SPEECH.h - 6.0);
    c.text(v.speech, &fonts.body, Rect { x: SPEECH.x + 18.0, y: SPEECH.y + (SPEECH.h - h) / 2.0, w: SPEECH.w - 36.0, h: h + 1.0 }, INK)?;
    cat(c, stage)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{community, mail, settings::Watched, telegram};

    fn place(i: &Item) -> Rect {
        match i {
            Item::Text(r, ..) | Item::Number(r, _) | Item::Mood(r, ..) | Item::Status(r, ..) | Item::Button(r, ..) | Item::Edit(r, ..) => *r,
        }
    }

    fn all_pages() -> impl Iterator<Item = Page> {
        Page::SETUP.into_iter().chain(Page::HELP)
    }

    #[test]
    fn nothing_overlaps_or_leaves_the_window() {
        let c = Canvas::new(WIDTH, HEIGHT, 1.0).unwrap();
        let fonts = Fonts::new(&c).unwrap();
        let community = Some(community::Account { token: String::new(), group: 1, name: "Копицентр".into(), since: 0 });
        let blank = Settings::default();
        let half = Settings { community: community.clone(), personal: Watched { on: true, proven: false }, ..Default::default() };
        let mail = Some(mail::Account { address: "a@mail.ru".into(), password: String::new(), since: 0 });
        let on = Watched { on: true, proven: true };
        let bot = Some(telegram::Account { token: String::new(), bot: "kuramych_bot".into() });
        let full = Settings { community, mail, bot, personal: on, max: on, ..Default::default() };
        let note = Some("VK ответил ошибкой".to_string());
        // With a browser of this PC the texts are longer.
        let chosen = browsers::all().pop().map_or(String::new(), |b| b.id);
        let own = Settings { browsers: std::array::from_fn(|_| chosen.clone()), ..full.clone() };
        for (s, notes, limited) in [
            (&own, Default::default(), false),
            (&own, std::array::from_fn(|_| note.clone()), true),
            (&blank, Default::default(), false),
            (&half, [note.clone(), None, None, None, None], true),
            (&full, Default::default(), true),
            (&full, std::array::from_fn(|_| note.clone()), false),
        ] {
            for page in all_pages() {
                let typed = Default::default();
                let view = View { s, notes: &notes, autostart: false, notices: true, limited, largest: 200, typed: &typed, speech: "", busy: false };
                let items = build(page, &view, &c, &fonts);
                let all: Vec<Rect> = items.iter().map(place).collect();
                for (i, a) in all.iter().enumerate() {
                    assert!(a.x >= 0.0 && a.y >= 0.0 && a.x + a.w <= WIDTH && a.y + a.h <= HEIGHT, "{page:?}: item {i} is outside: {a:?}");
                    assert!(a.x < SIDE || a.y >= NAV_Y || a.y + a.h <= SPEECH.y - 4.0, "{page:?}: item {i} is under the speech: {a:?}");
                    assert!(a.x >= SIDE || a.y + a.h <= CAT_PLACE.y, "{page:?}: item {i} covers the cat: {a:?}");
                    for (j, b) in all.iter().enumerate().skip(i + 1) {
                        let apart = a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y;
                        assert!(apart, "{page:?}: items {i} and {j} overlap: {a:?} {b:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn help_and_steps_lead_to_each_other() {
        let s = Settings::default();
        for page in [Page::Personal, Page::Mail, Page::Community, Page::Telegram, Page::Max] {
            assert_eq!(page.help().step(&s), page);
        }
        assert_eq!(Page::HelpTrouble.step(&s), Page::Start);
        assert_eq!((Page::Done.next(true), Page::HelpMoods.next(false)), (Page::Done, Page::HelpMoods));
    }

    #[test]
    fn hints_fit_the_speech() {
        let c = Canvas::new(WIDTH, HEIGHT, 1.0).unwrap();
        let fonts = Fonts::new(&c).unwrap();
        for page in all_pages() {
            assert!(c.measure(page.hint(&Settings::default()), &fonts.body, SPEECH.w - 36.0).unwrap().1 <= SPEECH.h - 6.0, "{page:?}");
        }
    }
}
