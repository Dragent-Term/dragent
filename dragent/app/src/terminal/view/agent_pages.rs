//! Live pages an agent answered with in a terminal. Among the blocks each is
//! a picture of itself: the list scrolls under what floats over it, where a
//! live page would stick out. Opened, it runs over the terminal.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::Arc;

use uuid::Uuid;
use warpui::elements::{
    Container, DispatchEventResult, Element, EventHandler, ParentElement, Stack,
};
use warpui::fonts::FamilyId;
use warpui::geometry::vector::vec2f;
use warpui::ViewContext;
use warpui_core::clipboard::ClipboardContent;

use super::agent_back::host;
use super::TerminalView;
use crate::chat::pages::element::{
    render_full_page, render_page_block, Around, Ask, Mouse, PageAct, PageShared, Place,
    MAX_PAGE_HEIGHT,
};
use crate::chat::pages::message::PageMessage;
use crate::chat::pages::web::PageWeb;
use crate::chat::pages::{document, preview};
use crate::chat::tab::acts::{Act, Tell};
use crate::chat::tab::picture_host::in_background;
use crate::terminal::suggestion::work::LivePage;
use crate::theme::Theme;

/// The most pictures kept; one further away is drawn again when it is seen.
const MOST: usize = 12;

#[derive(Clone)]
struct BlockPage {
    /// The block it is in.
    turn: u64,
    shared: Rc<RefCell<PageShared>>,
    mouse: Mouse,
    ask: Ask,
}

pub(crate) struct BlockPages {
    pages: RefCell<HashMap<Uuid, BlockPage>>,
    /// To be drawn out of sight, one at a time.
    waiting: VecDeque<Uuid>,
    drawing: bool,
    /// Those with a picture, the newest last.
    pictured: VecDeque<Uuid>,
    open: Option<Uuid>,
    around: Around,
}

impl Default for BlockPages {
    fn default() -> Self {
        Self {
            pages: RefCell::default(),
            waiting: VecDeque::new(),
            drawing: false,
            pictured: VecDeque::new(),
            open: None,
            around: Around {
                picture_only: true,
                ..Around::default()
            },
        }
    }
}

impl BlockPages {
    fn get(&self, id: Uuid) -> Option<BlockPage> {
        self.pages.borrow().get(&id).cloned()
    }

    /// `page` as it stands in block `turn`.
    pub fn block(
        &self,
        page: &LivePage,
        turn: u64,
        tell: &Tell,
        theme: &Theme,
        ui: FamilyId,
    ) -> Box<dyn Element> {
        let id = page.id;
        let mut pages = self.pages.borrow_mut();
        let page = pages.entry(id).or_insert_with(|| {
            let tell = tell.clone();
            tell.act(Act::Page(id, PageAct::Load));
            BlockPage {
                turn,
                shared: Rc::new(RefCell::new(PageShared::new(&page.title))),
                mouse: Mouse::default(),
                ask: Arc::new(move |act| tell.act(Act::Page(id, act))),
            }
        });
        render_page_block(
            &page.shared,
            &self.around,
            &page.ask,
            theme,
            ui,
            &page.mouse,
        )
    }

    /// `root` with the open page over it.
    pub fn over(&self, root: Box<dyn Element>, theme: &Theme, ui: FamilyId) -> Box<dyn Element> {
        let Some(page) = self.open.and_then(|id| self.get(id)) else {
            return root;
        };
        let place = Place {
            at: 0,
            of: 1,
            covers: false,
            fits: false,
        };
        let full = render_full_page(
            &page.shared,
            &self.around,
            &page.ask,
            theme,
            ui,
            &page.mouse,
            place,
        );
        let close = page.ask.clone();
        // What is under it hears neither presses nor keys.
        let full = EventHandler::new(
            Container::new(full)
                .with_background_color(theme.content_background())
                .finish(),
        )
        .on_left_mouse_down(|_, _, _| DispatchEventResult::StopPropagation)
        .on_keydown(move |_, _, keystroke| {
            if keystroke.key != "escape" {
                return DispatchEventResult::PropagateToParent;
            }
            close(PageAct::Close);
            DispatchEventResult::StopPropagation
        })
        .finish();
        Stack::new().with_child(root).with_child(full).finish()
    }

    #[cfg(test)]
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }
}

impl TerminalView {
    pub(super) fn block_page_act(&mut self, id: Uuid, act: PageAct, ctx: &mut ViewContext<Self>) {
        let Some(page) = self.agent_show.pages.get(id) else {
            return;
        };
        match act {
            PageAct::Load => self.load_block_page(id, &page, ctx),
            PageAct::Draw => {
                if !self.agent_show.pages.waiting.contains(&id) {
                    self.agent_show.pages.waiting.push_back(id);
                }
                self.draw_next_block_page(ctx);
            }
            PageAct::Open => self.open_block_page(id, &page, ctx),
            PageAct::Close => {
                self.agent_show.pages.open = None;
                let mut shared = page.shared.borrow_mut();
                (shared.open, shared.web) = (false, None);
                shared.starting_over();
                drop(shared);
                ctx.focus_self();
            }
            PageAct::Copy => {
                let source = page.shared.borrow().source.clone();
                if let Some(source) = source {
                    ctx.clipboard()
                        .write(ClipboardContent::plain_text(source.to_string()));
                    self.show_copied_toast(ctx);
                }
            }
            PageAct::Reload => {
                let mut shared = page.shared.borrow_mut();
                shared.starting_over();
                shared.asked = None;
                let document = shared
                    .source
                    .as_ref()
                    .map(|source| document::wrap(source, &self.theme));
                if let (Some(web), Some(document)) = (&shared.web, document) {
                    web.borrow_mut().load(&document);
                }
            }
            PageAct::Screen(screen) => {
                let mut shared = page.shared.borrow_mut();
                shared.sight = shared.sight.on(screen);
            }
            PageAct::Zoom(by) => {
                let mut shared = page.shared.borrow_mut();
                shared.sight = shared.sight.zoomed(by);
            }
            PageAct::Said(text) => self.block_page_said(id, &page, &text, ctx),
            // It is never live among the blocks, and always alone.
            PageAct::Point(_)
            | PageAct::Whole(_)
            | PageAct::Step(_)
            | PageAct::Fits
            | PageAct::Pictured(_) => return,
        }
        ctx.notify();
    }

    fn load_block_page(&mut self, id: Uuid, page: &BlockPage, ctx: &mut ViewContext<Self>) {
        let chat = self
            .agent_card(page.turn)
            .and_then(|card| card.work.at)
            .map(|(chat, _)| chat);
        let (folder, shared) = (self.folder_of(page.turn, ctx), page.shared.clone());
        let Some(chat) = chat else {
            shared.borrow_mut().problem = Some(crate::i18n::translate(
                "chat.page.gone",
                "This page is no longer there.",
            ));
            return;
        };
        in_background(
            ctx,
            move || host::page(&folder, chat, id),
            move |view, found, ctx| {
                match found {
                    Ok(html) => shared.borrow_mut().source = Some(Arc::from(html)),
                    Err(why) => shared.borrow_mut().problem = Some(why),
                }
                if view.agent_show.pages.open == Some(id) {
                    view.run_block_page(id, ctx);
                }
                ctx.notify();
            },
        );
    }

    fn draw_next_block_page(&mut self, ctx: &mut ViewContext<Self>) {
        let pages = &mut self.agent_show.pages;
        if pages.drawing {
            return;
        }
        let Some(id) = pages.waiting.pop_front() else {
            return;
        };
        let Some(page) = pages.get(id) else {
            return;
        };
        let (source, width) = (
            page.shared.borrow().source.clone(),
            page.shared.borrow().width,
        );
        let Some(source) = source else {
            return;
        };
        pages.drawing = true;
        let theme = self.theme;
        preview::draw(
            ctx,
            &source,
            width,
            MAX_PAGE_HEIGHT,
            &theme,
            move |view: &mut Self, drawn, ctx| {
                let pages = &mut view.agent_show.pages;
                pages.drawing = false;
                {
                    let mut shared = page.shared.borrow_mut();
                    match drawn {
                        Ok(drawn) => {
                            shared.height = drawn.height;
                            shared.set_shot(drawn.shot);
                        }
                        Err(why) if shared.picture.is_none() => shared.problem = Some(why),
                        Err(_) => {}
                    }
                }
                pages.pictured.retain(|held| *held != id);
                pages.pictured.push_back(id);
                if pages.pictured.len() > MOST {
                    let old = pages.pictured.pop_front().and_then(|old| pages.get(old));
                    if let Some(old) = old {
                        let mut shared = old.shared.borrow_mut();
                        (shared.picture, shared.asked) = (None, None);
                    }
                }
                view.draw_next_block_page(ctx);
                ctx.notify();
            },
        );
    }

    fn open_block_page(&mut self, id: Uuid, page: &BlockPage, ctx: &mut ViewContext<Self>) {
        self.agent_show.pages.open = Some(id);
        page.shared.borrow_mut().open = true;
        self.run_block_page(id, ctx);
        // Escape comes here.
        ctx.focus_self();
    }

    fn run_block_page(&mut self, id: Uuid, ctx: &mut ViewContext<Self>) {
        let Some(page) = self.agent_show.pages.get(id) else {
            return;
        };
        let mut shared = page.shared.borrow_mut();
        let Some(source) = shared.source.clone().filter(|_| shared.web.is_none()) else {
            return;
        };
        let Some(window) = ctx.windows().platform_window(ctx.window_id()) else {
            return;
        };
        let ask = page.ask.clone();
        let say = Rc::new(move |text| ask(PageAct::Said(text)));
        let size = vec2f(shared.width.max(1.0), shared.shown_height());
        shared.starting_over();
        match PageWeb::create(window, &document::wrap(&source, &self.theme), size, say) {
            Ok(web) => shared.web = Some(Rc::new(RefCell::new(web))),
            Err(why) => {
                shared.open = false;
                self.agent_show.pages.open = None;
                self.input_notice = Some(why);
            }
        }
    }

    fn block_page_said(
        &mut self,
        id: Uuid,
        page: &BlockPage,
        text: &str,
        ctx: &mut ViewContext<Self>,
    ) {
        let open = self.agent_show.pages.open == Some(id);
        let Some(message) = page.shared.borrow_mut().hear(text).filter(|_| open) else {
            return;
        };
        match message {
            PageMessage::Height(_) => {
                let mut shared = page.shared.borrow_mut();
                if !std::mem::replace(&mut shared.ready, true) {
                    if let Some(web) = &shared.web {
                        web.borrow().run(&document::room_script(true));
                    }
                }
            }
            PageMessage::Escape => self.block_page_act(id, PageAct::Close, ctx),
            PageMessage::OpenLink(url) => self.open_web_link(url, ctx),
            PageMessage::OpenImage { url, .. } => {
                in_background(
                    ctx,
                    move || crate::chat::tab::pages::image_file(&url),
                    |view, file, ctx| {
                        if let Some(file) = file {
                            view.view_pictures(vec![file], 0, ctx);
                        }
                    },
                );
            }
            // There is no message box to put a choice in here.
            PageMessage::Used | PageMessage::Wheel(_) | PageMessage::Pick { .. } => {}
        }
    }
}
