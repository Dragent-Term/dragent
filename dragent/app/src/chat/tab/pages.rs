//! Live pages in this tab: read from the host when they come into view, drawn
//! out of sight for their picture, and started for real when pointed at.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use dragent_host::chat::{ChatAnswer, ChatRequest};
use uuid::Uuid;
use warpui::elements::Element;
use warpui::fonts::FamilyId;
use warpui::geometry::vector::vec2f;
use warpui::r#async::Timer;
use warpui::ViewContext;
use warpui_core::clipboard::ClipboardContent;

use super::acts::{Act, Tell};
use super::view::{in_background, ChatTabEvent, ChatTabView};
use dragent_viewer::terminal::render::cards::choices::Pick;
use crate::chat::actions::ChatAction;
use crate::chat::composer::answers::Answer;
use crate::chat::pages::app_host::{self, AppParts};
use crate::chat::pages::beside::{Beside, Split};
use crate::chat::pages::element::{
    self, render_full_page, render_page_block, Around, Ask, Mouse, PageAct, PageShared, Place,
    MAX_PAGE_HEIGHT,
};
use crate::chat::pages::message::PageMessage;
use crate::chat::pages::pool::{Admit, Pool};
use crate::chat::pages::web::{PageWeb, Shot, PICTURES};
use crate::chat::pages::{document, preview, Shown};
use crate::theme::Theme;

/// How long the conversation rests before pages come alive again.
const SCROLL_REST: Duration = Duration::from_millis(180);
/// How long a new width rests before pages are drawn for it.
const WIDTH_REST: Duration = Duration::from_millis(200);
/// How long a page gets to answer a click before it is photographed.
const AFTER_USE: Duration = Duration::from_millis(400);
/// How long a page the pointer left waits for its last picture.
const LEAVING: Duration = Duration::from_millis(400);
/// The most pictures kept; one further away is drawn again when it is seen.
const MAX_PICTURES: usize = 24;

#[derive(Clone)]
struct Page {
    shared: Rc<RefCell<PageShared>>,
    mouse: Mouse,
    ask: Ask,
    /// Set when this page is an app an MCP tool came with.
    app: Option<Arc<AppParts>>,
}

impl Page {
    /// It has a pane of its own now.
    fn give_room(&self) {
        let shared = self.shared.borrow();
        if let Some(web) = shared.web.as_ref().filter(|_| shared.ready) {
            web.borrow().run(&document::room_script(true));
        }
    }

    /// What runs: an app has its host in front of it.
    fn running(&self, source: &str, theme: &Theme) -> String {
        match &self.app {
            Some(app) => app.running(source, theme),
            None => source.to_string(),
        }
    }
}

pub struct Pages {
    pages: RefCell<HashMap<Uuid, Page>>,
    pool: RefCell<Pool>,
    /// Pages to be drawn out of sight, one at a time.
    waiting: VecDeque<Uuid>,
    drawing: bool,
    /// Pages with a picture, the newest last.
    pictured: VecDeque<Uuid>,
    /// Out of the conversation: beside it, or over it.
    open: Option<Uuid>,
    /// The one that was open last, to go back to.
    last: Option<Uuid>,
    split: Split,
    /// The pointer left it; it stays until its picture is up to date.
    leaving: Option<Uuid>,
    /// A picture is due after the person used it.
    due: Option<Uuid>,
    scrolls: Cell<u64>,
    around: Around,
    started: web_time::Instant,
}

impl Default for Pages {
    fn default() -> Self {
        Self {
            pages: Default::default(),
            pool: Default::default(),
            waiting: Default::default(),
            drawing: false,
            pictured: Default::default(),
            open: None,
            last: None,
            split: Default::default(),
            leaving: None,
            due: None,
            scrolls: Default::default(),
            around: Default::default(),
            started: web_time::Instant::now(),
        }
    }
}

fn short(id: Uuid) -> u64 {
    id.as_u64_pair().1
}

impl Pages {
    fn now_ms(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    fn get(&self, id: Uuid) -> Option<Page> {
        self.pages.borrow().get(&id).cloned()
    }

    fn page(&self, shown: &Shown, tell: &Tell) -> Page {
        let id = shown.id;
        let mut pages = self.pages.borrow_mut();
        let page = pages.entry(id).or_insert_with(|| {
            let tell = tell.clone();
            tell.act(Act::Page(id, PageAct::Load));
            Page {
                shared: Rc::new(RefCell::new(PageShared::new(&shown.title))),
                mouse: Mouse::default(),
                ask: std::sync::Arc::new(move |act| tell.act(Act::Page(id, act))),
                app: shown.app.clone(),
            }
        });
        page.clone()
    }

    /// A page in the conversation.
    pub fn block(&self, shown: &Shown, tell: &Tell, theme: &Theme, ui: FamilyId) -> Box<dyn Element> {
        let page = self.page(shown, tell);
        render_page_block(&page.shared, &self.around, &page.ask, theme, ui, &page.mouse)
    }

    /// The conversation with the open page next to it, or in front of it.
    pub fn with_open(
        &self,
        conversation: Box<dyn Element>,
        all: &[Shown],
        theme: &Theme,
        ui: FamilyId,
    ) -> Box<dyn Element> {
        let Some((id, page)) = self.open.and_then(|id| Some((id, self.get(id)?))) else {
            return conversation;
        };
        let place = Place {
            at: all.iter().position(|each| each.id == id).unwrap_or(0),
            of: all.len(),
            covers: self.split.covers(),
            fits: self.split.fits(),
        };
        let Page { shared, mouse, ask, .. } = page;
        let open = render_full_page(&shared, &self.around, &ask, theme, ui, &mouse, place);
        Beside::new(conversation, open, self.split.clone(), ask, *theme).finish()
    }

    /// The page open beside the conversation, if any.
    pub(super) fn open_id(&self) -> Option<Uuid> {
        self.open
    }

    /// The page to go back to with all of them closed.
    pub fn to_reopen(&self, all: &[Shown]) -> Option<Uuid> {
        if self.open.is_some() {
            return None;
        }
        let last = self.last.filter(|last| all.iter().any(|each| each.id == *last));
        last.or_else(|| all.last().map(|each| each.id))
    }

    /// What Escape does while a page is over the conversation.
    pub fn way_back(&self) -> Option<Act> {
        self.open.filter(|_| self.split.covers()).map(|id| Act::Page(id, PageAct::Close))
    }

    /// Live pages end above `floor`.
    pub fn floor(&self) -> Rc<Cell<f32>> {
        self.around.floor.clone()
    }

    /// The choices in the pages show which of them are picked.
    pub fn show_picked(&self, answers: &[Answer]) {
        let picked: Vec<(String, String)> = answers
            .iter()
            .flat_map(|answer| answer.said.iter().map(|said| (answer.question.clone(), said.clone())))
            .collect();
        let script = document::picked_script(&picked);
        for page in self.pages.borrow().values() {
            if let Some(web) = &page.shared.borrow().web {
                web.borrow().run(&script);
            }
        }
    }

    pub fn set_theme(&self, theme: &Theme) {
        let script = document::theme_script(theme);
        let app = app_host::theme_script(theme);
        for page in self.pages.borrow().values() {
            if let Some(web) = &page.shared.borrow().web {
                web.borrow().run(&script);
                if page.app.is_some() {
                    web.borrow().run(&app);
                }
            }
        }
    }

    /// `id` has a new picture: the oldest one makes room.
    fn pictured(&mut self, id: Uuid) {
        self.pictured.retain(|held| *held != id);
        self.pictured.push_back(id);
        while self.pictured.len() > MAX_PICTURES {
            let Some(page) = self.pictured.pop_front().and_then(|old| self.get(old)) else { continue };
            let mut shared = page.shared.borrow_mut();
            shared.picture = None;
            shared.asked = None;
        }
    }

    /// The HTML of an app that another call already read.
    fn same_app(&self, kept: Uuid) -> Option<Arc<str>> {
        let pages = self.pages.borrow();
        let mut same = pages.values().filter(|page| page.app.as_ref().is_some_and(|app| app.page == kept));
        same.find_map(|page| page.shared.borrow().source.clone())
    }

    fn any_pointed_at(&self) -> bool {
        self.pages.borrow().values().any(|page| page.shared.borrow().pointed_at)
    }

    /// `id` may be live now; the one that gives way is stopped.
    fn admit(&self, id: Uuid, used: bool) -> bool {
        let now = self.now_ms();
        let gone = match self.pool.borrow_mut().admit(short(id), now, used) {
            Admit::Already | Admit::Added => None,
            Admit::Replaced(old) => Some(old),
            Admit::Full => return false,
        };
        for (id, page) in self.pages.borrow().iter() {
            if Some(short(*id)) == gone {
                let mut shared = page.shared.borrow_mut();
                shared.web = None;
                shared.starting_over();
            }
        }
        true
    }
}

impl ChatTabView {
    pub(super) fn page_act(&mut self, id: Uuid, act: PageAct, ctx: &mut ViewContext<Self>) {
        let Some(page) = self.pages.get(id) else { return };
        match act {
            PageAct::Load => self.load_page(id, ctx),
            PageAct::Draw => {
                if !self.pages.waiting.contains(&id) {
                    self.pages.waiting.push_back(id);
                }
                let first = page.shared.borrow().picture.is_none();
                if first {
                    return self.draw_next_page(ctx);
                }
                ctx.spawn(Timer::after(WIDTH_REST), |view, _, ctx| view.draw_next_page(ctx));
            }
            // Beside the conversation it is live there, not here.
            PageAct::Point(_) if self.pages.open == Some(id) => {}
            PageAct::Point(true) => {
                if self.pages.leaving == Some(id) {
                    self.pages.leaving = None;
                }
                page.shared.borrow_mut().pointed_at = true;
                self.start_page(id, false, ctx);
                ctx.notify();
            }
            PageAct::Point(false) => self.leave_page(id, ctx),
            PageAct::Open => self.open_page(id, ctx),
            PageAct::Close => {
                self.close_page(ctx);
                self.focus_box(ctx);
            }
            PageAct::Whole(whole) => {
                self.pages.split.whole.set(whole);
                if whole {
                    // Escape comes here.
                    ctx.focus_self();
                } else {
                    self.focus_box(ctx);
                }
                ctx.notify();
            }
            PageAct::Step(by) => {
                let all = self.all_pages();
                let at = all.iter().position(|each| each.id == id);
                let next = at.and_then(|at| {
                    all.get((at as isize + by).rem_euclid(all.len() as isize) as usize)
                });
                if let Some(next) = next.filter(|next| next.id != id) {
                    self.pages.page(next, &self.tell);
                    self.open_page(next.id, ctx);
                }
            }
            PageAct::Fits => {
                if self.pages.way_back().is_some() {
                    ctx.focus_self();
                }
                ctx.notify();
            }
            PageAct::Screen(screen) => {
                let mut shared = page.shared.borrow_mut();
                shared.sight = shared.sight.on(screen);
                ctx.notify();
            }
            PageAct::Zoom(by) => {
                let mut shared = page.shared.borrow_mut();
                shared.sight = shared.sight.zoomed(by);
                ctx.notify();
            }
            PageAct::Copy => {
                let source = page.shared.borrow().source.clone();
                if let Some(source) = source {
                    ctx.clipboard().write(ClipboardContent::plain_text(source.to_string()));
                    self.show_toast(ctx);
                }
            }
            PageAct::Reload => {
                let mut shared = page.shared.borrow_mut();
                shared.starting_over();
                shared.asked = None;
                let document = shared
                    .source
                    .as_ref()
                    .map(|source| document::wrap(&page.running(source, &self.theme), &self.theme));
                if let (Some(web), Some(document)) = (&shared.web, document) {
                    web.borrow_mut().load(&document);
                }
                ctx.notify();
            }
            PageAct::Said(text) => self.page_said(id, &page, &text, ctx),
            PageAct::Pictured(shot) => {
                self.page_pictured(id, &page, shot);
                if page.shared.borrow().picture.is_some() {
                    self.pages.pictured(id);
                }
                ctx.notify();
            }
        }
    }

    /// The chat's pages, oldest first.
    pub(super) fn all_pages(&self) -> Vec<Shown> {
        self.chat.conversation().pages().to_vec()
    }

    /// Open `id`, which may not have been drawn yet.
    pub(super) fn reopen_page(&mut self, id: Uuid, ctx: &mut ViewContext<Self>) {
        if let Some(shown) = self.all_pages().iter().find(|each| each.id == id) {
            self.pages.page(shown, &self.tell);
            self.open_page(id, ctx);
        }
    }

    fn open_page(&mut self, id: Uuid, ctx: &mut ViewContext<Self>) {
        if self.pages.open == Some(id) {
            return;
        }
        self.side_gives_way(ctx);
        self.close_page(ctx);
        let Some(page) = self.pages.get(id) else { return };
        {
            let mut shared = page.shared.borrow_mut();
            shared.open = true;
            shared.pointed_at = false;
        }
        self.pages.open = Some(id);
        self.pages.last = Some(id);
        self.start_page(id, true, ctx);
        // One that starts now is given it with its first height.
        page.give_room();
        if self.pages.way_back().is_some() {
            // Escape comes here.
            ctx.focus_self();
        }
        self.rows.redraw();
        ctx.notify();
    }

    /// Back into the conversation with the one that is open.
    fn close_page(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(id) = self.pages.open.take() else { return };
        self.pages.split.whole.set(false);
        let Some(page) = self.pages.get(id) else { return };
        page.shared.borrow_mut().open = false;
        let web = page.shared.borrow().web.clone();
        if let Some(web) = web {
            // Back to the reply's width, for its height there.
            let shared = page.shared.borrow();
            web.borrow_mut().park(vec2f(shared.width.max(1.0), shared.shown_height()));
            web.borrow().run(&document::room_script(false));
            web.borrow().run("window.__dragentMeasure && window.__dragentMeasure();");
        }
        self.photograph_later(id, ctx);
        self.rows.redraw();
        ctx.notify();
    }

    fn load_page(&mut self, id: Uuid, ctx: &mut ViewContext<Self>) {
        let (Some(chat), host) = (self.chat.id(), self.host.clone()) else { return };
        // Calls of one tool share the page that is kept.
        let app = self.pages.get(id).and_then(|page| page.app);
        let kept = app.map_or(id, |app| app.page);
        let here = self.pages.same_app(kept);
        in_background(
            ctx,
            move || match here {
                Some(html) => Ok(html),
                None => match host.chat(ChatRequest::Page { chat, id: kept })? {
                    ChatAnswer::Page { html } => Ok(Arc::from(html)),
                    _ => Err(crate::i18n::translate("chat.page.gone", "This page is no longer there.")),
                },
            },
            move |view, found, ctx| {
                let Some(page) = view.pages.get(id) else { return };
                {
                    let mut shared = page.shared.borrow_mut();
                    match found {
                        Ok(html) => shared.source = Some(html),
                        Err(why) => shared.problem = Some(why),
                    }
                }
                if view.pages.open == Some(id) {
                    view.start_page(id, true, ctx);
                }
                view.page_changed(ctx);
            },
        );
    }

    /// Its height or what is in its frame is another: lay the rows out again.
    fn page_changed(&mut self, ctx: &mut ViewContext<Self>) {
        self.rows.redraw();
        if self.active() {
            ctx.notify();
        }
    }

    fn draw_next_page(&mut self, ctx: &mut ViewContext<Self>) {
        if self.pages.drawing {
            return;
        }
        let Some(id) = self.pages.waiting.pop_front() else { return };
        let Some(page) = self.pages.get(id) else { return };
        let (source, width, live) = {
            let shared = page.shared.borrow();
            (shared.source.clone(), shared.width, shared.web.is_some() && shared.ready)
        };
        let Some(source) = source else { return };
        if live {
            // What the person did in it stays: photograph that one instead.
            self.photograph_later(id, ctx);
            return self.draw_next_page(ctx);
        }
        self.pages.drawing = true;
        let theme = self.theme;
        let drawn_from = page.running(&source, &theme);
        preview::draw(ctx, &drawn_from, width, MAX_PAGE_HEIGHT, &theme, move |view, drawn, ctx| {
            view.pages.drawing = false;
            {
                let mut shared = page.shared.borrow_mut();
                match drawn {
                    Ok(drawn) if !shared.ready => {
                        shared.height = drawn.height;
                        shared.set_shot(drawn.shot);
                    }
                    Ok(_) => {}
                    Err(why) if shared.picture.is_none() && !shared.ready => shared.problem = Some(why),
                    Err(_) => {}
                }
            }
            if page.shared.borrow().picture.is_some() {
                view.pages.pictured(id);
            }
            view.page_changed(ctx);
            view.draw_next_page(ctx);
        });
    }

    /// Have it run, out of sight until it has drawn.
    fn start_page(&mut self, id: Uuid, keep: bool, ctx: &mut ViewContext<Self>) {
        let Some(page) = self.pages.get(id) else { return };
        let mut shared = page.shared.borrow_mut();
        let Some(source) = shared.source.clone() else { return };
        if shared.web.is_some() {
            drop(shared);
            self.pages.admit(id, keep);
            return;
        }
        drop(shared);
        if !self.pages.admit(id, keep) {
            return;
        }
        shared = page.shared.borrow_mut();
        let Some(window) = ctx.windows().platform_window(ctx.window_id()) else { return };
        let ask = page.ask.clone();
        let say = Rc::new(move |text| ask(PageAct::Said(text)));
        let size = vec2f(shared.width.max(1.0), shared.shown_height());
        shared.starting_over();
        let document = document::wrap(&page.running(&source, &self.theme), &self.theme);
        match PageWeb::create(window, &document, size, say) {
            Ok(web) => shared.web = Some(Rc::new(RefCell::new(web))),
            Err(why) => {
                self.pages.pool.borrow_mut().leave(short(id));
                self.pages.open = None;
                page.shared.borrow_mut().open = false;
                self.notice = Some(why);
            }
        }
    }

    fn page_said(&mut self, id: Uuid, page: &Page, text: &str, ctx: &mut ViewContext<Self>) {
        let now = self.pages.now_ms();
        let Some(message) = page.shared.borrow_mut().hear(text) else { return };
        match message {
            PageMessage::Height(height) => {
                let first = !std::mem::replace(&mut page.shared.borrow_mut().ready, true);
                if first {
                    if self.pages.open == Some(id) {
                        page.give_room();
                    }
                    self.pages.show_picked(&self.answers);
                }
                // Over the whole pane it has another width, and room to spare.
                let grew = self.pages.open != Some(id) && page.shared.borrow_mut().grew(height, now);
                if grew {
                    self.page_changed(ctx);
                } else if first {
                    ctx.notify();
                }
            }
            PageMessage::Used => {
                page.shared.borrow_mut().used_ms = Some(now);
                self.pages.pool.borrow_mut().touch(short(id), now, true);
                if self.pages.open != Some(id) {
                    self.photograph_later(id, ctx);
                }
            }
            PageMessage::Wheel(by) => {
                if self.pages.open != Some(id) {
                    self.rows.scroll_by(by);
                    self.moved(ctx);
                }
            }
            // A script can ask without a click: only a page in use may.
            PageMessage::OpenLink(url) => {
                if self.pages.open == Some(id) || page.shared.borrow().pointed_at {
                    ctx.emit(ChatTabEvent::OpenLink(url));
                }
            }
            PageMessage::OpenImage { url, .. } => {
                if self.pages.open == Some(id) || page.shared.borrow().pointed_at {
                    self.open_page_image(url, ctx);
                }
            }
            PageMessage::Pick { question, answer } => {
                if self.pages.open == Some(id) || page.shared.borrow().pointed_at {
                    let pick = Pick { question, answer, many: false };
                    self.row_action(ChatAction::PickAnswer(pick), ctx);
                    // What was chosen is over the message box: let it be seen.
                    if self.pages.open == Some(id) && self.pages.split.covers() {
                        let act = if self.pages.split.fits() { PageAct::Whole(false) } else { PageAct::Close };
                        self.page_act(id, act, ctx);
                    }
                }
            }
            PageMessage::Escape => {
                if self.pages.open == Some(id) && self.pages.way_back().is_some() {
                    self.page_act(id, PageAct::Close, ctx);
                } else {
                    self.focus_box(ctx);
                }
            }
        }
    }

    /// A page's picture is part of the page: it is put in a file to be viewed.
    fn open_page_image(&mut self, url: String, ctx: &mut ViewContext<Self>) {
        in_background(ctx, move || image_file(&url), |view, file, ctx| {
            if let Some(file) = file {
                view.act(Act::OpenPicture { all: vec![file], at: 0 }, ctx);
            }
        });
    }

    fn photograph(&self, page: &Page) {
        let (web, ask) = (page.shared.borrow().web.clone(), page.ask.clone());
        let Some(web) = web.filter(|_| PICTURES) else { return ask(PageAct::Pictured(None)) };
        let web = web.borrow();
        web.picture(Box::new(move |shot| ask(PageAct::Pictured(shot))));
    }

    /// Its picture follows what the person does in it.
    fn photograph_later(&mut self, id: Uuid, ctx: &mut ViewContext<Self>) {
        if self.pages.due.replace(id) == Some(id) {
            return;
        }
        ctx.spawn(Timer::after(AFTER_USE), move |view, _, _| {
            if view.pages.due == Some(id) {
                view.pages.due = None;
            }
            let Some(page) = view.pages.get(id).filter(|_| view.pages.open != Some(id)) else { return };
            {
                // Out of sight it takes the size it has in the conversation.
                let shared = page.shared.borrow();
                let size = vec2f(shared.width.max(1.0), shared.shown_height());
                if let Some(web) = &shared.web {
                    let mut web = web.borrow_mut();
                    if !web.on_screen() {
                        web.park(size);
                    }
                }
            }
            view.photograph(&page);
        });
    }

    fn leave_page(&mut self, id: Uuid, ctx: &mut ViewContext<Self>) {
        let Some(page) = self.pages.get(id) else { return };
        let live = page.shared.borrow().ready;
        if !live || !PICTURES {
            page.shared.borrow_mut().pointed_at = false;
            return ctx.notify();
        }
        self.pages.leaving = Some(id);
        self.photograph(&page);
        ctx.spawn(Timer::after(LEAVING), move |view, _, ctx| {
            if view.pages.leaving == Some(id) {
                view.pages.leaving = None;
                page.shared.borrow_mut().pointed_at = false;
                ctx.notify();
            }
        });
    }

    fn page_pictured(&mut self, id: Uuid, page: &Page, shot: Option<Shot>) {
        let mut shared = page.shared.borrow_mut();
        if self.pages.open != Some(id) {
            if let Some(shot) = shot {
                shared.asked = Some(element::look(shared.width, &self.theme));
                shared.set_shot(shot);
            }
        }
        if self.pages.leaving == Some(id) {
            self.pages.leaving = None;
            shared.pointed_at = false;
        }
        // Parked for this picture only.
        if let Some(web) = shared.web.as_ref().filter(|_| !shared.pointed_at) {
            if !web.borrow().on_screen() {
                web.borrow_mut().hide();
            }
        }
    }

    /// The conversation moves under a page: its picture moves with it.
    pub(super) fn pages_scrolled(&mut self, ctx: &mut ViewContext<Self>) {
        if !self.pages.any_pointed_at() {
            return;
        }
        let scroll = self.pages.scrolls.get() + 1;
        self.pages.scrolls.set(scroll);
        self.pages.around.scrolling.set(true);
        ctx.spawn(Timer::after(SCROLL_REST), move |view, _, ctx| {
            if view.pages.scrolls.get() == scroll {
                view.pages.around.scrolling.set(false);
                ctx.notify();
            }
        });
    }
}

/// `data:image/png;base64,…` as a file the viewer opens. Not an SVG: that can
/// hold scripts, which would run once the file is opened in a browser.
pub(crate) fn image_file(url: &str) -> Option<std::path::PathBuf> {
    use base64::Engine;
    use std::hash::{Hash, Hasher};
    let (about, data) = url.strip_prefix("data:image/")?.split_once(',')?;
    let kind = about.split(';').next()?;
    let ending = match kind {
        "png" | "gif" | "webp" | "bmp" => kind,
        "jpeg" | "jpg" => "jpg",
        _ => return None,
    };
    let bytes = if about.ends_with(";base64") {
        base64::engine::general_purpose::STANDARD.decode(data).ok()?
    } else {
        unescaped(data)
    };
    let mut name = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut name);
    let folder = std::env::temp_dir().join("dragent-page-images");
    std::fs::create_dir_all(&folder).ok()?;
    let file = folder.join(format!("{:016x}.{ending}", name.finish()));
    std::fs::write(&file, bytes).ok()?;
    Some(file)
}

/// `%3Csvg%3E` as it is meant.
fn unescaped(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        let code = bytes.get(at + 1..at + 3).filter(|_| byte == b'%');
        let code = code.and_then(|code| std::str::from_utf8(code).ok());
        match code.and_then(|code| u8::from_str_radix(code, 16).ok()) {
            Some(code) => {
                out.push(code);
                at += 3;
            }
            None => {
                out.push(byte);
                at += 1;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_in_a_page_becomes_a_file() {
        let file = image_file("data:image/png;base64,iVBORw0KGgo=").unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"\x89PNG\r\n\x1a\n");
        assert!(image_file("data:image/svg+xml,%3Csvg a='1'%2F%3E").is_none());
        assert_eq!(unescaped("%3Csvg%3E 100%"), b"<svg> 100%");
        assert!(image_file("data:text/html,x").is_none());
        assert!(image_file("data:image/x-odd;base64,AAAA").is_none());
    }

    #[test]
    fn the_oldest_page_nobody_used_gives_way() {
        let (tell, _acts) = Tell::new();
        let pages = Pages::default();
        let ids: Vec<Uuid> = (0..4).map(|_| Uuid::new_v4()).collect();
        for id in &ids {
            pages.page(&Shown { id: *id, title: "x".into(), app: None }, &tell).shared.borrow_mut().ready = true;
        }
        assert!(pages.admit(ids[0], true));
        assert!(pages.admit(ids[1], false));
        assert!(pages.admit(ids[2], false));
        assert!(pages.admit(ids[3], false));
        let ready = |id: &Uuid| pages.get(*id).unwrap().shared.borrow().ready;
        assert_eq!(ids.iter().map(ready).collect::<Vec<_>>(), [true, false, true, true]);
    }
}
