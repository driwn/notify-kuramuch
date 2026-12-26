//! What the setup window says and how it looks. Every page is a short list of steps for people who
//! have never set up anything. No window handles here, only the picture.
use crate::{
    browser,
    canvas::{Canvas, Font, Rgb},
    inbox::Source,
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
    Owner,
    Done,
}

impl Page {
    pub const ALL: [Page; 6] = [Page::Start, Page::Personal, Page::Mail, Page::Community, Page::Owner, Page::Done];

    fn label(self) -> &'static str {
        match self {
            Page::Start => "Начало",
            Page::Personal => "Личка VK",
            Page::Mail => "Почта Mail.ru",
            Page::Community => "Сообщество VK",
            Page::Owner => "Владелец",
            Page::Done => "Итог",
        }
    }

    pub fn next(self, forward: bool) -> Page {
        let i = self as usize;
        Self::ALL[if forward { (i + 1).min(5) } else { i.saturating_sub(1) }]
    }

    /// What the cat says until something happens.
    pub fn hint(self, s: &Settings) -> &'static str {
        match self {
            Page::Start => "Нажмите «Начать», и я всё покажу по шагам.",
            Page::Personal => "Идите сверху вниз, по одному пункту. Спешить некуда.",
            Page::Mail => "Пароль для меня создаёт сама почта. Обычный пароль от ящика не подойдёт.",
            Page::Community => "Ключ длинный, набирать его не нужно: скопируйте и нажмите «Вставить».",
            Page::Owner => "Если никто не отвечает, пусть владелец об этом узнает.",
            Page::Done if !s.personal && s.mail.is_none() && s.community.is_none() => "Следить пока не за чем. Выберите слева, что подключить.",
            Page::Done => "Я уже слежу. Настройки потом открываются правой кнопкой по мне или по значку у часов.",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Act {
    Go(Page),
    Guide,
    Watch,
    Browser(usize),
    OpenVkSettings,
    SetUpBrowser,
    RestoreBrowser,
    OpenVk,
    TestPersonal,
    OpenMail,
    Paste(Field),
    ConnectMail,
    DisconnectMail,
    OpenKeys,
    ConnectCommunity,
    DisconnectCommunity,
    OpenChat,
    ConnectOwner,
    DisconnectOwner,
    Autostart,
    Sound,
    Smooth,
    Close,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Field {
    Point,
    Mail,
    MailPassword,
    Group,
    Key,
    Owner,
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
    Choice(bool),
    Switch(bool),
    /// In the left column: (number, connected, open now).
    Step(usize, bool, bool),
}

pub enum Item {
    Text(Rect, String, Style),
    Number(Rect, usize),
    /// Connected or not, with a title and details.
    Status(Rect, Option<bool>, String, String),
    Button(Rect, String, Act, Face),
    Edit(Rect, Field, &'static str),
}

/// Everything the pages depend on.
pub struct View<'a> {
    pub s: &'a Settings,
    pub notes: &'a [Option<String>; 3],
    pub browsers: &'a [usize],
    pub autostart: bool,
    pub typed: &'a [String; 6],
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

    /// A numbered step, with what to press on the right.
    fn step(&mut self, s: &str, button: Option<(&str, Act)>) {
        self.n += 1;
        let (x, room) = (LEFT + INDENT, if button.is_some() { BUTTON_W + 16.0 } else { 0.0 });
        let w = RIGHT - x - room;
        let text = (self.height)(s, Style::Body, w);
        let h = text.max(if button.is_some() { ROW } else { 24.0 });
        self.items.push(Item::Number(Rect { x: LEFT, y: self.y + (h - 24.0).min(8.0) / 2.0, w: 24.0, h: 24.0 }, self.n));
        self.items.push(Item::Text(Rect { x, y: self.y + if text < h { (h - text) / 2.0 } else { 0.0 }, w, h: text }, s.into(), Style::Body));
        if let Some((label, act)) = button {
            let r = Rect { x: RIGHT - BUTTON_W, y: self.y + (h - ROW) / 2.0, w: BUTTON_W, h: ROW };
            self.items.push(Item::Button(r, label.into(), act, Face::Plain));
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

    fn switch(&mut self, label: &str, act: Act, on: bool) {
        self.items.push(Item::Button(Rect { x: LEFT, y: self.y, w: RIGHT - LEFT, h: 28.0 }, label.into(), act, Face::Switch(on)));
        self.y += 30.0;
    }
}

fn connected(page: Page, s: &Settings) -> bool {
    match page {
        Page::Start => !s.point.is_empty(),
        Page::Personal => s.personal && s.proven,
        Page::Mail => s.mail.is_some(),
        Page::Community => s.community.is_some(),
        Page::Owner => s.community.as_ref().is_some_and(|c| c.owner != 0),
        Page::Done => false,
    }
}

pub fn build(page: Page, v: &View, c: &Canvas, fonts: &Fonts) -> Vec<Item> {
    let s = v.s;
    let height = |t: &str, style: Style, w: f32| c.measure(t, fonts.of(style), w).map_or(20.0, |m| m.1);
    let mut f = Flow { y: 24.0, n: 0, items: Vec::new(), height: &height };
    for (i, p) in Page::ALL.into_iter().enumerate() {
        let r = Rect { x: 14.0, y: 66.0 + i as f32 * 42.0, w: SIDE - 28.0, h: 36.0 };
        f.items.push(Item::Button(r, p.label().into(), Act::Go(p), Face::Step(i + 1, connected(p, s), p == page)));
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
            f.text("Сейчас вместе меня настроим, это минут десять. Я буду сам открывать нужные страницы, а вы нажимайте то, что написано. Что не нужно, пропускайте: вернуться можно в любой момент.", Style::Body, 22.0);
            f.text("Как называется эта точка?", Style::Bold, 12.0);
            f.edit(Field::Point, "например, Ленина 5", false);
            f.text("Название увидит владелец, когда заказчику долго не отвечают.", Style::Small, 22.0);
            f.button("Подробная инструкция с картинками", Act::Guide, Face::Plain, 290.0);
        }
        Page::Personal => {
            f.items.push(Item::Text(Rect { x: LEFT, y: f.y, w: 320.0, h: 31.0 }, "Личка VK".into(), Style::Head));
            f.y += 43.0;
            let watch = Rect { x: RIGHT - 190.0, y: 26.0, w: 190.0, h: 28.0 };
            f.items.push(Item::Button(watch, "Следить за личкой".into(), Act::Watch, Face::Switch(s.personal)));
            let b = browser::by_id(&s.browser);
            f.step("В каком браузере на этом компьютере открыт VK?", None);
            f.y -= 4.0;
            let mut x = LEFT + INDENT;
            for i in v.browsers {
                let name = browser::ALL[*i].name;
                let w = c.measure(name, &fonts.button, 300.0).map_or(100.0, |m| m.0) + 32.0;
                f.items.push(Item::Button(Rect { x, y: f.y, w, h: ROW }, name.into(), Act::Browser(*i), Face::Choice(browser::ALL[*i].id == b.id)));
                x += w + 8.0;
            }
            f.y += ROW + 12.0;
            f.step(
                "Откройте настройки VK и включите уведомления о личных сообщениях. Если браузер спросит, нажмите «Разрешить».",
                Some(("Открыть настройки VK", Act::OpenVkSettings)),
            );
            if b.can_be_set_up() {
                f.step(
                    "Теперь уберём уведомления других сайтов, чтобы мне не мешала реклама. Windows спросит разрешение, нажмите «Да». В меню браузера появится надпись «Управляется вашей организацией», так и должно быть.",
                    Some(("Настроить браузер", Act::SetUpBrowser)),
                );
            } else {
                f.step("В настройках этого браузера разрешите уведомления для vk.com, а остальным сайтам запретите. Здесь я сам не умею.", None);
            }
            f.step("Закройте все окна браузера и откройте VK снова.", Some(("Открыть VK", Act::OpenVk)));
            f.step("Нажмите «Проверить» и попросите кого-нибудь написать вам в личку.", Some(("Проверить", Act::TestPersonal)));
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
            f.button("Отключить почту", Act::DisconnectMail, Face::Plain, 180.0);
        }
        Page::Mail => {
            f.text("Почта Mail.ru", Style::Head, 14.0);
            f.step("Впишите адрес почты, на которую пишут заказчики.", None);
            f.edit(Field::Mail, "например, kopi@mail.ru", false);
            f.step(
                "Откройте страницу паролей. Там нажмите «Создать», назовите пароль «Кот» и нажмите «Продолжить».",
                Some(("Открыть Mail.ru", Act::OpenMail)),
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
            f.button("Отключить сообщество", Act::DisconnectCommunity, Face::Plain, 210.0);
        }
        Page::Community => {
            f.text("Сообщество VK", Style::Head, 14.0);
            f.step("Впишите ссылку на ваше сообщество (группу).", None);
            f.edit(Field::Group, "например, vk.com/kopicentr", false);
            f.step(
                "Откройте страницу ключей и нажмите «Создать ключ». Если она не открылась: сообщество → «Управление» → «Работа с API».",
                Some(("Открыть VK", Act::OpenKeys)),
            );
            f.step("Поставьте галочку про доступ к сообщениям сообщества, нажмите «Создать» и подтвердите.", None);
            f.step("Скопируйте ключ и вставьте сюда.", None);
            f.edit(Field::Key, "ключ доступа", true);
            f.button("Подключить сообщество", Act::ConnectCommunity, Face::Main, 220.0);
        }
        Page::Owner if done => {
            f.text("Сообщения владельцу", Style::Head, 18.0);
            f.status(Some(true), "Подключено", &s.owner_page);
            f.y += 8.0;
            f.text("Если заказчику не отвечают 10 минут, владелец получит сообщение в VK: какая точка, кто ждёт и сколько.", Style::Body, 18.0);
            f.button("Больше не писать", Act::DisconnectOwner, Face::Plain, 180.0);
        }
        Page::Owner => {
            f.text("Сообщения владельцу", Style::Head, 14.0);
            f.text("Если заказчику не отвечают 10 минут, я напишу владельцу в VK от имени сообщества.", Style::Body, 16.0);
            if s.community.is_none() {
                f.text("Для этого сначала нужно подключить сообщество VK.", Style::Bold, 14.0);
                f.button("Подключить сообщество", Act::Go(Page::Community), Face::Main, 220.0);
            } else {
                f.step("Впишите страницу владельца.", None);
                f.edit(Field::Owner, "например, vk.com/ivanov", false);
                f.step(
                    "VK разрешает писать только тому, кто написал первым. Пусть владелец со своей страницы отправит сообществу любое слово.",
                    Some(("Открыть переписку", Act::OpenChat)),
                );
                f.step("Нажмите кнопку: владельцу придёт первое сообщение от меня.", None);
                f.button("Проверить и включить", Act::ConnectOwner, Face::Main, 210.0);
            }
        }
        Page::Done => {
            let any = s.personal || s.mail.is_some() || s.community.is_some();
            f.text(if any { "Как я слежу" } else { "Пока ничего не подключено" }, Style::Head, 12.0);
            let mut row = |title: &str, on: bool, source: Option<Source>, good: String, off: &str| {
                let note = source.and_then(|s| v.notes[s as usize].as_deref());
                match (on, note) {
                    (false, _) => f.status(None, title, off),
                    (true, Some(n)) => f.status(Some(false), title, n),
                    (true, None) => f.status(Some(true), title, &good),
                }
            };
            row(
                "Личка VK",
                s.personal,
                Some(Source::Personal),
                format!("Слежу через {}{}", browser::by_id(&s.browser).name, if s.proven { "" } else { ", ещё не проверено" }),
                "Не слежу",
            );
            row("Почта Mail.ru", s.mail.is_some(), Some(Source::Mail), s.mail.as_ref().map_or(String::new(), |m| m.address.clone()), "Не подключена");
            row(
                "Сообщество VK",
                s.community.is_some(),
                Some(Source::Community),
                s.community.as_ref().map_or(String::new(), |c| c.name.clone()),
                "Не подключено",
            );
            row("Владелец", connected(Page::Owner, s), None, "Напишу ему через 10 минут без ответа".into(), "Не пишу");
            f.y += 10.0;
            f.switch("Запускать меня вместе с Windows (советую включить)", Act::Autostart, v.autostart);
            f.switch("Звук, когда приходит сообщение", Act::Sound, s.sound);
            f.switch("Плавная анимация (выключите, если компьютер тормозит)", Act::Smooth, s.smooth);
        }
    }

    let nav = |x: f32, w: f32| Rect { x, y: NAV_Y, w, h: 38.0 };
    if page != Page::Start {
        f.items.push(Item::Button(nav(LEFT, 110.0), "Назад".into(), Act::Go(page.next(false)), Face::Plain));
    }
    let (label, act, main) = match page {
        Page::Start => ("Начать", Act::Go(Page::Personal), true),
        Page::Done => ("Готово", Act::Close, true),
        _ if done => ("Дальше", Act::Go(page.next(true)), true),
        _ => ("Пропустить", Act::Go(page.next(true)), false),
    };
    f.items.push(Item::Button(nav(RIGHT - 150.0, 150.0), label.into(), act, if main { Face::Main } else { Face::Plain }));
    if page == Page::Done {
        f.items.push(Item::Button(nav(LEFT + 122.0, 130.0), "Инструкция".into(), Act::Guide, Face::Plain));
    }
    if page == Page::Personal && browser::by_id(&s.browser).is_set_up() {
        f.items.push(Item::Button(nav(LEFT + 122.0, 210.0), "Вернуть браузер как было".into(), Act::RestoreBrowser, Face::Link));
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
        Face::Link => c.text(label, &fonts.button, *r, if t.hover { ACCENT_DARK } else { GREY })?,
        Face::Choice(on) => {
            let back = if on || t.hover { CREAM } else { 0xFFFFFF };
            c.panel(&inner, 9.0, back, if on { ACCENT } else { 0xC9BDAE }, if on { 2.0 } else { 1.0 })?;
            c.text(label, &fonts.button, *r, if on { ACCENT_DARK } else { INK })?;
        }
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
    c.text("Мистер Курамыч", &fonts.bold, Rect { x: 24.0, y: 28.0, w: SIDE - 30.0, h: 24.0 }, INK)?;
    for item in items {
        match item {
            Item::Text(r, s, style) => c.text(s, fonts.of(*style), Rect { h: r.h + 2.0, ..*r }, if *style == Style::Small { GREY } else { INK })?,
            Item::Number(r, n) => {
                c.oval(r.x + 12.0, r.y + 12.0, 12.0, 12.0, CREAM)?;
                c.text(&n.to_string(), &fonts.button, Rect { y: r.y - 1.0, ..*r }, ACCENT_DARK)?;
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
                let shown =
                    if matches!(field, Field::MailPassword | Field::Key) { "•".repeat(typed.chars().count().min(40)) } else { typed.clone() };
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
    use crate::{community, mail};

    fn place(i: &Item) -> Rect {
        match i {
            Item::Text(r, ..) | Item::Number(r, _) | Item::Status(r, ..) | Item::Button(r, ..) | Item::Edit(r, ..) => *r,
        }
    }

    #[test]
    fn nothing_overlaps_or_leaves_the_window() {
        let c = Canvas::new(WIDTH, HEIGHT, 1.0).unwrap();
        let fonts = Fonts::new(&c).unwrap();
        let account = |owner| community::Account { token: String::new(), group: 1, name: "Копицентр".into(), owner, since: 0 };
        let blank = Settings::default();
        let half = Settings { community: Some(account(0)), browser: "opera".into(), ..Default::default() };
        let mail = Some(mail::Account { address: "a@mail.ru".into(), password: String::new(), since: 0 });
        let full = Settings { community: Some(account(1)), mail, point: "Ленина 5".into(), ..Default::default() };
        let note = Some("VK ответил ошибкой".to_string());
        for (s, notes) in [(&blank, [None, None, None]), (&half, [note.clone(), None, None]), (&full, [note.clone(), note.clone(), note])] {
            for page in Page::ALL {
                let view =
                    View { s, notes: &notes, browsers: &[0, 1, 2, 3, 4], autostart: false, typed: &Default::default(), speech: "", busy: false };
                let items = build(page, &view, &c, &fonts);
                let all: Vec<Rect> = items.iter().map(place).collect();
                for (i, a) in all.iter().enumerate() {
                    assert!(a.x >= 0.0 && a.y >= 0.0 && a.x + a.w <= WIDTH && a.y + a.h <= HEIGHT, "{page:?}: item {i} is outside: {a:?}");
                    assert!(a.x < SIDE || a.y >= NAV_Y || a.y + a.h <= SPEECH.y - 4.0, "{page:?}: item {i} is under the speech: {a:?}");
                    for (j, b) in all.iter().enumerate().skip(i + 1) {
                        let apart = a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y;
                        assert!(apart, "{page:?}: items {i} and {j} overlap: {a:?} {b:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn hints_fit_the_speech() {
        let c = Canvas::new(WIDTH, HEIGHT, 1.0).unwrap();
        let fonts = Fonts::new(&c).unwrap();
        for page in Page::ALL {
            assert!(c.measure(page.hint(&Settings::default()), &fonts.body, SPEECH.w - 36.0).unwrap().1 <= SPEECH.h - 6.0, "{page:?}");
        }
    }
}
