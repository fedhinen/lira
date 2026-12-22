//! Editor de notas por bloques al estilo Notion. Cada bloque es su propio campo y tiene un
//! tipo (texto, título, viñeta, numerada, tarea) que se guarda como Markdown en `text`
//! (`# `, `- `, `1. `, `- [ ] `; 4 espacios por nivel), así el esquema, la exportación y el
//! prompt no cambian.
//! Enter parte el bloque (en una lista vacía la cierra), Shift+Enter mete un salto de línea,
//! Backspace al principio quita el tipo o une con el anterior, ↑/↓ saltan de bloque y
//! Tab/Shift+Tab sangran listas. Los atajos Markdown al principio cambian el tipo; `/` en un
//! bloque vacío abre el menú de tipos. El asa ⠿ arrastra el bloque o, con un clic, abre
//! convertir/duplicar/borrar.
//! Cada bloque guarda el `t_sec` de reunión en que se escribió su primer carácter; se ve
//! al pasar el ratón. Se guarda con debounce de 500 ms.
use crate::components::{checkbox, icon, tooltip};
use crate::orchestrator::Orchestrator;
use crate::theme::*;
use gpui::{
    AnyElement, ClickEvent, Context, Entity, FontWeight, IntoElement, KeyDownEvent,
    MouseDownEvent, ParentElement, Pixels, Render, SharedString, Styled, Subscription, Task,
    Window, anchored, deferred, div, prelude::*, px,
};
use gpui_component::Sizable;
use gpui_component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit_assets::IconName;
use lira_core::{MeetingId, NoteBlock};
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Text,
    H1,
    H2,
    H3,
    Bullet,
    Numbered,
    Todo(bool),
}
use Kind::*;

impl Kind {
    fn is_list(self) -> bool {
        matches!(self, Bullet | Numbered | Todo(_))
    }
    /// Tamaño, interlineado y peso del texto. El `Textarea` impone los suyos, así que se
    /// le aplican a él (no al div padre) y sirven también para alinear marcador y asa.
    fn metrics(self) -> (Pixels, Pixels, FontWeight) {
        match self {
            H1 => (px(22.), px(30.), FontWeight::SEMIBOLD),
            H2 => (px(18.), px(26.), FontWeight::SEMIBOLD),
            H3 => (px(15.), px(22.), FontWeight::SEMIBOLD),
            _ => (px(14.), px(22.), FontWeight::NORMAL),
        }
    }
    /// Tipo del bloque que crea Enter debajo.
    fn next(self) -> Kind {
        match self {
            Todo(_) => Todo(false),
            k if k.is_list() => k,
            _ => Text,
        }
    }
}

/// Tipos del menú: nombre, palabras para filtrar con `/`, atajo Markdown e icono.
const KINDS: [(Kind, &str, &str, &str, IconName); 7] = [
    (Text, "Texto", "texto text parrafo", "", IconName::Pilcrow),
    (H1, "Título 1", "titulo 1 h1 heading", "#", IconName::Heading1),
    (H2, "Título 2", "titulo 2 h2 heading", "##", IconName::Heading2),
    (H3, "Título 3", "titulo 3 h3 heading", "###", IconName::Heading3),
    (Bullet, "Lista", "lista vinetas bullet", "-", IconName::List),
    (Numbered, "Lista numerada", "lista numerada numbered", "1.", IconName::ListOrdered),
    (Todo(false), "Tarea", "tarea casilla todo check", "[]", IconName::SquareCheck),
];

#[derive(Clone, Copy, PartialEq)]
enum Item {
    Turn(Kind),
    Duplicate,
    Delete,
}

/// Menú abierto sobre `block`: el de `/` (filtra y se maneja con teclado) o el del asa.
struct Menu {
    block: usize,
    slash: bool,
    sel: usize,
}

/// Lo que se arrastra con el asa; también es su vista previa.
#[derive(Clone)]
struct DragBlock {
    ix: usize,
    label: SharedString,
}

impl Render for DragBlock {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        body()
            .max_w(px(320.))
            .px(px(8.))
            .py(px(4.))
            .rounded(R_SM)
            .bg(c(SURFACE))
            .border_1()
            .border_color(c(HAIRLINE))
            .shadow(shadow_lg())
            .opacity(0.9)
            .overflow_hidden()
            .whitespace_nowrap()
            .child(self.label.clone())
    }
}

/// `"    - [x] hola"` → `(Todo(true), 1, "hola")`. Los títulos solo valen sin sangría.
fn parse(s: &str) -> (Kind, usize, &str) {
    let body = s.trim_start_matches(' ');
    let depth = (s.len() - body.len()) / 4;
    const LISTS: [(&str, Kind); 7] = [
        ("- [ ] ", Todo(false)),
        ("- [x] ", Todo(true)),
        ("- [X] ", Todo(true)),
        ("[] ", Todo(false)),
        ("[ ] ", Todo(false)),
        ("- ", Bullet),
        ("* ", Bullet),
    ];
    for (p, k) in LISTS {
        if let Some(r) = body.strip_prefix(p) {
            return (k, depth, r);
        }
    }
    if let Some((n, r)) = body.split_once(". ")
        && (1..=3).contains(&n.len())
        && n.bytes().all(|b| b.is_ascii_digit())
    {
        return (Numbered, depth, r);
    }
    for (p, k) in [("### ", H3), ("## ", H2), ("# ", H1)] {
        if let Some(r) = s.strip_prefix(p) {
            return (k, 0, r);
        }
    }
    (Text, 0, s)
}

fn to_md(kind: Kind, depth: usize, n: usize, body: &str) -> String {
    let pad = "    ".repeat(depth);
    match kind {
        Text => body.into(),
        H1 => format!("# {body}"),
        H2 => format!("## {body}"),
        H3 => format!("### {body}"),
        Bullet => format!("{pad}- {body}"),
        Numbered => format!("{pad}{n}. {body}"),
        Todo(done) => format!("{pad}- [{}] {body}", if done { 'x' } else { ' ' }),
    }
}

/// Sangría efectiva (como mucho un nivel bajo el elemento de lista anterior, para que el
/// Markdown sea válido) y número de cada bloque de lista numerada.
fn outline(blocks: &[(Kind, usize)]) -> Vec<(usize, usize)> {
    let mut count: Vec<usize> = Vec::new();
    (blocks.iter())
        .map(|&(k, d)| {
            if !k.is_list() {
                count.clear();
                return (0, 0);
            }
            let d = d.min(count.len());
            count.resize(d + 1, 0);
            count[d] = if k == Numbered { count[d] + 1 } else { 0 };
            (d, count[d])
        })
        .collect()
}

struct Block {
    /// `None` hasta que el bloque tiene texto.
    at: Option<f64>,
    kind: Kind,
    depth: usize,
    editor: Entity<TextareaState>,
    _sub: Subscription,
}

pub struct NotesTab {
    id: MeetingId,
    blocks: Vec<Block>,
    menu: Option<Menu>,
    save: Option<Task<()>>,
}

pub use lira_store::mmss;

/// Parte `text` en el byte `cur` (ajustado a un límite de carácter) para Enter.
fn split_at_cursor(text: &str, cur: usize) -> (String, String) {
    let mut cur = cur.min(text.len());
    while !text.is_char_boundary(cur) {
        cur -= 1;
    }
    let (a, b) = text.split_at(cur);
    (a.trim_end_matches('\n').into(), b.trim_start_matches('\n').into())
}

impl NotesTab {
    pub fn new(id: MeetingId, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let notes = Orchestrator::global(cx)
            .read(cx)
            .core
            .store
            .notes(id)
            .unwrap_or_default();
        let mut this = Self {
            id,
            blocks: Vec::new(),
            menu: None,
            save: None,
        };
        for n in notes {
            let (kind, depth, body) = parse(&n.text);
            let b = this.block(kind, depth, body.into(), Some(n.at), window, cx);
            this.blocks.push(b);
        }
        if this.blocks.is_empty() {
            let b = this.block(Text, 0, String::new(), None, window, cx);
            b.editor.update(cx, |e, cx| {
                e.set_placeholder(
                    "Escribe tus notas, o «/» para elegir un tipo de bloque.",
                    window,
                    cx,
                )
            });
            this.blocks.push(b);
        }
        this
    }

    fn block(
        &self,
        kind: Kind,
        depth: usize,
        text: String,
        at: Option<f64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Block {
        let editor = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 100_000)
                .soft_wrap(true)
                .submit_on_enter(true)
                .default_value(text)
        });
        let _sub = cx.subscribe_in(&editor, window, |this: &mut Self, ed, e: &InputEvent, window, cx| match e {
            InputEvent::Change => this.changed(ed, window, cx),
            InputEvent::PressEnter { secondary: false, shift: false } => this.split(ed, window, cx),
            _ => {}
        });
        Block { at, kind, depth, editor, _sub }
    }

    fn ix(&self, ed: &Entity<TextareaState>) -> Option<usize> {
        self.blocks.iter().position(|b| &b.editor == ed)
    }

    fn outline(&self) -> Vec<(usize, usize)> {
        outline(&self.blocks.iter().map(|b| (b.kind, b.depth)).collect::<Vec<_>>())
    }

    /// Tiempo de reunión ahora; fuera de la grabación, el último conocido.
    fn now(&self, cx: &Context<Self>) -> f64 {
        Orchestrator::global(cx)
            .read(cx)
            .elapsed_for(self.id)
            .unwrap_or_else(|| self.blocks.iter().filter_map(|b| b.at).fold(0.0, f64::max))
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(last) = self.blocks.len().checked_sub(1) {
            self.focus_block(last, true, window, cx);
        }
    }

    fn focus_block(&self, i: usize, at_end: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.blocks[i].editor.update(cx, |e, cx| {
            let pos = if at_end { e.value().len() } else { 0 };
            e.set_selected_range(pos..pos, cx);
            e.focus(window, cx);
        });
    }

    fn changed(&mut self, ed: &Entity<TextareaState>, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.now(cx);
        let Some(i) = self.ix(ed) else { return };
        let value = ed.read(cx).value();
        if let Some(m) = self.menu.as_mut().filter(|m| m.slash && m.block == i) {
            if value.starts_with('/') {
                m.sel = 0;
            } else {
                self.menu = None;
            }
        }
        if &*value == "/" {
            self.menu = Some(Menu { block: i, slash: true, sel: 0 });
        }
        let b = &mut self.blocks[i];
        if &*value != "/" && b.kind == Text {
            // Atajo Markdown al principio de un bloque de texto: cambia el tipo.
            let (kind, depth, body) = parse(&value);
            if kind != Text {
                let body = body.to_string();
                (b.kind, b.depth) = (kind, depth);
                ed.update(cx, |e, cx| e.set_value(body, window, cx));
            }
        }
        if b.at.is_none() && !b.editor.read(cx).value().trim().is_empty() {
            b.at = Some(now);
        }
        self.dirty(cx);
    }

    fn dirty(&mut self, cx: &mut Context<Self>) {
        Orchestrator::global(cx).update(cx, |o, _| o.unsaved_notes = true);
        self.save = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(500))
                .await;
            let _ = this.update(cx, |this, cx| this.flush(cx));
        }));
        cx.notify();
    }

    /// Enter: lo que hay tras el cursor pasa a un bloque nuevo debajo. En una lista vacía,
    /// la cierra (el bloque pasa a texto).
    fn split(&mut self, ed: &Entity<TextareaState>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.ix(ed) else { return };
        let (text, cur) = {
            let s = ed.read(cx);
            (s.value(), s.cursor())
        };
        let (kind, depth, at) = (self.blocks[i].kind, self.blocks[i].depth, self.blocks[i].at);
        if kind.is_list() && text.trim().is_empty() {
            (self.blocks[i].kind, self.blocks[i].depth) = (Text, 0);
            return self.dirty(cx);
        }
        let (left, right) = split_at_cursor(&text, cur);
        // Enter al principio: el bloque baja con su tipo y deja uno vacío encima.
        let (top, bottom) = if left.trim().is_empty() {
            (if kind.is_list() { kind.next() } else { Text }, kind)
        } else {
            (kind, kind.next())
        };
        let b = &mut self.blocks[i];
        b.kind = top;
        if left.trim().is_empty() {
            b.at = None;
        }
        ed.update(cx, |e, cx| e.set_value(left, window, cx));
        let next_at = if right.trim().is_empty() { None } else { at };
        let depth = if bottom.is_list() { depth } else { 0 };
        let b = self.block(bottom, depth, right, next_at, window, cx);
        self.blocks.insert(i + 1, b);
        self.focus_block(i + 1, false, window, cx);
        self.dirty(cx);
    }

    /// Backspace al principio: el bloque se une al final del anterior.
    fn merge_up(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let b = self.blocks.remove(i);
        let tail = b.editor.read(cx).value();
        let prev = &mut self.blocks[i - 1];
        prev.at = prev.at.or(b.at);
        let head = prev.editor.read(cx).value();
        let pos = head.len();
        prev.editor.update(cx, |e, cx| {
            e.set_value(format!("{head}{tail}"), window, cx);
            e.set_selected_range(pos..pos, cx);
            e.focus(window, cx);
        });
        self.dirty(cx);
    }

    /// Tab / Shift+Tab en una lista.
    fn indent(&mut self, i: usize, delta: isize, cx: &mut Context<Self>) {
        if !self.blocks[i].kind.is_list() {
            return;
        }
        let eff = self.outline()[i].0;
        // `outline` recorta el máximo; aquí solo se parte de lo que se ve.
        self.blocks[i].depth = (eff as isize + delta).max(0) as usize;
        self.dirty(cx);
    }

    fn toggle(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Todo(done) = self.blocks[i].kind {
            self.blocks[i].kind = Todo(!done);
            self.dirty(cx);
        }
    }

    /// Asa soltada sobre la fila `to` (el bloque queda encima de ella; `len` = al final).
    fn move_block(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        if from >= self.blocks.len() || to == from || to == from + 1 {
            return;
        }
        let b = self.blocks.remove(from);
        self.blocks.insert(if from < to { to - 1 } else { to }, b);
        self.menu = None;
        self.dirty(cx);
    }

    fn items(&self, cx: &Context<Self>) -> Vec<Item> {
        let Some(m) = &self.menu else { return vec![] };
        let kinds = KINDS.iter().map(|k| Item::Turn(k.0));
        if !m.slash {
            return kinds.chain([Item::Duplicate, Item::Delete]).collect();
        }
        let Some(b) = self.blocks.get(m.block) else { return vec![] };
        let q = b.editor.read(cx).value().trim_start_matches('/').to_lowercase();
        (KINDS.iter())
            .filter(|(_, label, keys, _, _)| label.to_lowercase().contains(&q) || keys.contains(&q))
            .map(|k| Item::Turn(k.0))
            .collect()
    }

    fn apply(&mut self, item: Item, window: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = self.menu.take() else { return };
        let i = m.block;
        if i >= self.blocks.len() {
            return;
        }
        match item {
            Item::Turn(kind) => {
                let b = &mut self.blocks[i];
                b.kind = kind;
                if !kind.is_list() {
                    b.depth = 0;
                }
                if m.slash {
                    b.at = None;
                    b.editor.update(cx, |e, cx| e.set_value("", window, cx));
                }
                self.focus_block(i, true, window, cx);
            }
            Item::Duplicate => {
                let b = &self.blocks[i];
                let (kind, depth, at, text) = (b.kind, b.depth, b.at, b.editor.read(cx).value());
                let copy = self.block(kind, depth, text.into(), at, window, cx);
                self.blocks.insert(i + 1, copy);
                self.focus_block(i + 1, true, window, cx);
            }
            Item::Delete => {
                self.blocks.remove(i);
                if self.blocks.is_empty() {
                    let b = self.block(Text, 0, String::new(), None, window, cx);
                    self.blocks.push(b);
                }
                self.focus_block(i.min(self.blocks.len() - 1), true, window, cx);
            }
        }
        self.dirty(cx);
    }

    fn key(&mut self, i: usize, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if i >= self.blocks.len() {
            return;
        }
        let key = e.keystroke.key.as_str();
        let mods = e.keystroke.modifiers;
        if key == "escape" && self.menu.take().is_some() {
            cx.notify();
            return cx.stop_propagation();
        }
        // Menú de `/` abierto en este bloque: ↑/↓ eligen y Enter aplica.
        let items = self.items(cx);
        if let Some(m) = self.menu.as_mut().filter(|m| m.slash && m.block == i)
            && !items.is_empty()
            && !mods.modified()
        {
            let n = items.len();
            match key {
                "up" | "left" => m.sel = (m.sel + n - 1) % n,
                "down" | "right" => m.sel = (m.sel + 1) % n,
                "enter" => {
                    let item = items[m.sel.min(n - 1)];
                    self.apply(item, window, cx);
                }
                _ => return,
            }
            cx.notify();
            return cx.stop_propagation();
        }
        if key == "tab" && !(mods.control || mods.platform || mods.alt) {
            self.indent(i, if mods.shift { -1 } else { 1 }, cx);
            return cx.stop_propagation();
        }
        if mods.modified() {
            return;
        }
        let s = self.blocks[i].editor.read(cx);
        let (len, cur, sel) = (s.value().len(), s.cursor(), s.selected_range());
        let map = s.display_map();
        let (row, last_row) = (map.offset_to_display_row(cur, false), map.offset_to_display_row(len, true));
        match key {
            "backspace" if sel.is_empty() && cur == 0 && self.blocks[i].kind != Text => {
                (self.blocks[i].kind, self.blocks[i].depth) = (Text, 0);
                self.dirty(cx);
            }
            "backspace" if i > 0 && sel.is_empty() && cur == 0 => self.merge_up(i, window, cx),
            "up" if i > 0 && row == 0 => self.focus_block(i - 1, true, window, cx),
            "down" if i + 1 < self.blocks.len() && row == last_row => {
                self.focus_block(i + 1, false, window, cx)
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    /// Guarda ya lo pendiente (también al cambiar de pestaña o de reunión).
    pub fn flush(&mut self, cx: &mut Context<Self>) {
        if self.save.take().is_none() {
            return;
        }
        let kept: Vec<(&Block, String)> = (self.blocks.iter())
            .map(|b| (b, b.editor.read(cx).value().trim().to_string()))
            .filter(|(_, text)| !text.is_empty())
            .collect();
        let shape: Vec<_> = kept.iter().map(|(b, _)| (b.kind, b.depth)).collect();
        let notes: Vec<NoteBlock> = (kept.iter().zip(outline(&shape)))
            .map(|((b, text), (depth, n))| NoteBlock {
                at: b.at.unwrap_or_default(),
                text: to_md(b.kind, depth, n, text),
            })
            .collect();
        let id = self.id;
        Orchestrator::global(cx).update(cx, |o, cx| {
            o.save_notes(id, &notes);
            cx.notify();
        });
    }

    fn menu_el(&self, cx: &mut Context<Self>) -> AnyElement {
        let items = self.items(cx);
        let slash = self.menu.as_ref().is_some_and(|m| m.slash);
        let sel = slash.then(|| self.menu.as_ref().map_or(0, |m| m.sel).min(items.len().saturating_sub(1)));
        let kind_info = |k: Kind| KINDS.iter().find(|x| x.0 == k).copied().unwrap_or(KINDS[0]);
        let tiles = items.iter().enumerate().filter_map(|(j, &item)| {
            let Item::Turn(k) = item else { return None };
            let (_, label, _, hint, name) = kind_info(k);
            let tip = if hint.is_empty() { label.to_string() } else { format!("{label} · {hint}") };
            Some(
                div()
                    .id(j)
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(34.))
                    .rounded(R_SM)
                    .cursor_pointer()
                    .when(sel == Some(j), |d| d.bg(c(HOVER)))
                    .hover(|s| s.bg(c(HOVER)))
                    .tooltip(tooltip(tip))
                    .on_click(cx.listener(move |this, _: &ClickEvent, w, cx| this.apply(item, w, cx)))
                    .child(icon(name, 18., INK)),
            )
        });
        let actions = items.iter().enumerate().filter_map(|(j, &item)| {
            let (name, label, color) = match item {
                Item::Duplicate => (IconName::Copy, "Duplicar", INK),
                Item::Delete => (IconName::Trash, "Borrar", DANGER),
                Item::Turn(_) => return None,
            };
            Some(
                div()
                    .id(j)
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(CONTROL_H)
                    .px(px(8.))
                    .rounded(R_SM)
                    .text_size(px(13.))
                    .text_color(c(color))
                    .cursor_pointer()
                    .hover(|s| s.bg(c(HOVER)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, w, cx| this.apply(item, w, cx)))
                    .child(icon(name, 16., color))
                    .child(label),
            )
        });
        // Las casillas no llevan texto: en el menú de `/` se nombra la elegida abajo.
        let footer = sel.and_then(|j| match items.get(j) {
            Some(Item::Turn(k)) => Some(kind_info(*k)),
            _ => None,
        });
        let label = |t: &'static str| section_label().px(px(6.)).pt(px(4.)).pb(px(4.)).child(t);
        deferred(
            anchored().snap_to_window_with_margin(px(8.)).child(
                div()
                    .id("block-menu")
                    .occlude()
                    .mt(px(4.))
                    .p(px(6.))
                    .flex()
                    .flex_col()
                    .bg(c(SURFACE))
                    .border_1()
                    .border_color(c(HAIRLINE))
                    .rounded(R_LG)
                    .shadow(shadow_lg())
                    .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                        this.menu = None;
                        cx.notify();
                    }))
                    .child(label(if slash { "Básico" } else { "Convertir en" }))
                    .child(div().flex().gap(px(2.)).children(tiles))
                    .when(!slash, |d| d.child(label("Acciones").pt(px(8.))).children(actions))
                    .when_some(footer, |d, (_, name, _, hint, _)| {
                        d.child(
                            caption()
                                .flex()
                                .justify_between()
                                .mt(px(6.))
                                .pt(px(6.))
                                .px(px(6.))
                                .border_t_1()
                                .border_color(c(HAIRLINE))
                                .child(name)
                                .child(text_mono(div()).text_color(c(TERTIARY)).child(hint)),
                        )
                    }),
            ),
        )
        .with_priority(1)
        .into_any_element()
    }
}

impl Render for NotesTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let outline = self.outline();
        let menu_at = self.menu.as_ref().map(|m| m.block).filter(|_| !self.items(cx).is_empty());
        let len = self.blocks.len();
        let mut rows: Vec<AnyElement> = Vec::with_capacity(len + 1);
        for (i, b) in self.blocks.iter().enumerate() {
            let (depth, n) = outline[i];
            let (size, line_h, weight) = b.kind.metrics();
            let label: SharedString = b.editor.read(cx).value().lines().next().unwrap_or("").to_string().into();
            let marker = |d: gpui::Div| {
                d.flex_none().w(px(24.)).h(line_h).flex().items_center().text_color(c(SECONDARY))
            };
            let marker: Option<AnyElement> = match b.kind {
                Bullet => Some(marker(div()).justify_center().child("•").into_any_element()),
                Numbered => Some(marker(div()).justify_end().pr(px(6.)).child(format!("{n}.")).into_any_element()),
                Todo(done) => Some(
                    marker(div())
                        .justify_center()
                        .child(
                            checkbox(("todo", i), done)
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.toggle(i, cx))),
                        )
                        .into_any_element(),
                ),
                _ => None,
            };
            // `xsmall` deja 4 px de padding interno a los lados; el margen negativo lo anula.
            let editor = Textarea::new(&b.editor)
                .appearance(false)
                .bordered(false)
                .xsmall()
                .ml(px(-4.))
                .text_size(size)
                .line_height(line_h)
                .font_weight(weight)
                .when(b.kind == Todo(true), |t| t.text_color(c(TERTIARY)).line_through());
            let heading_gap = match b.kind {
                H1 => 16.,
                H2 => 12.,
                H3 => 8.,
                _ => 0.,
            };
            rows.push(
                div()
                    .group("note-block")
                    .relative()
                    .flex()
                    .flex_col()
                    .py(px(1.))
                    .when(i > 0, |d| d.pt(px(1. + heading_gap)))
                    .border_t_2()
                    .border_color(transparent())
                    .drag_over::<DragBlock>(|s, _, _, _| s.border_color(c(ACCENT)))
                    .on_drop(cx.listener(move |this, d: &DragBlock, _, cx| this.move_block(d.ix, i, cx)))
                    .capture_key_down(cx.listener(move |this, e, w, cx| this.key(i, e, w, cx)))
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .pr(px(56.))
                            .pl(px(24. * depth as f32))
                            .children(marker)
                            .child(div().flex_1().min_w_0().child(editor)),
                    )
                    // Asa en el margen izquierdo, a la altura de la primera línea.
                    .child(
                        div()
                            .id(("grip", i))
                            .absolute()
                            .left(px(-24.))
                            .top(px(1. + if i > 0 { heading_gap } else { 0. }))
                            .w(px(20.))
                            .h(line_h)
                            .rounded(R_XS)
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_grab()
                            .invisible()
                            .group_hover("note-block", |s| s.visible())
                            .hover(|s| s.bg(c(HOVER)))
                            .tooltip(tooltip("Arrastra para mover · clic para opciones"))
                            .on_drag(DragBlock { ix: i, label }, |d, _, _, cx| cx.new(|_| d.clone()))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.menu = Some(Menu { block: i, slash: false, sel: 0 });
                                cx.notify();
                            }))
                            .child(icon(IconName::GripVertical, 14., TERTIARY)),
                    )
                    // Hora de reunión en que se escribió, a la derecha.
                    .children(b.at.map(|at| {
                        text_mono(div())
                            .absolute()
                            .right(px(0.))
                            .top(px(1. + if i > 0 { heading_gap } else { 0. }))
                            .h(line_h)
                            .flex()
                            .items_center()
                            .text_color(c(TERTIARY))
                            .invisible()
                            .group_hover("note-block", |s| s.visible())
                            .child(mmss(at))
                    }))
                    .when(menu_at == Some(i), |d| d.child(self.menu_el(cx)))
                    .into_any_element(),
            );
        }
        // Zona final: soltar aquí lleva el bloque al final.
        rows.push(
            div()
                .h(px(72.))
                .border_t_2()
                .border_color(transparent())
                .drag_over::<DragBlock>(|s, _, _, _| s.border_color(c(ACCENT)))
                .on_drop(cx.listener(move |this, d: &DragBlock, _, cx| this.move_block(d.ix, len, cx)))
                .into_any_element(),
        );
        div()
            .id("notes-scroll")
            .size_full()
            .overflow_y_scroll()
            // El asa vive en el padding de la ventana (32 px): sin esto el scroll la recorta.
            .ml(px(-28.))
            .pl(px(28.))
            .child(div().flex().flex_col().pt(px(8.)).children(rows))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_at_cursor_trims_and_respects_chars() {
        assert_eq!(split_at_cursor("uno dos", 3), ("uno".into(), " dos".into()));
        assert_eq!(split_at_cursor("a\n\nb", 2), ("a".into(), "b".into()));
        assert_eq!(split_at_cursor("añ", 2), ("a".into(), "ñ".into()));
        assert_eq!(split_at_cursor("fin", 99), ("fin".into(), "".into()));
        assert_eq!(mmss(65.9), "01:05");
    }

    #[test]
    fn markdown_round_trip() {
        for (md, kind, depth, body) in [
            ("hola", Text, 0, "hola"),
            ("# T", H1, 0, "T"),
            ("### T", H3, 0, "T"),
            ("- a", Bullet, 0, "a"),
            ("    - [x] hecho", Todo(true), 1, "hecho"),
            ("- [ ] por hacer", Todo(false), 0, "por hacer"),
            ("    2. dos", Numbered, 1, "dos"),
        ] {
            assert_eq!(parse(md), (kind, depth, body), "{md}");
            let n = if kind == Numbered { 2 } else { 0 };
            assert_eq!(to_md(kind, depth, n, body), md);
        }
        // Atajos que se escriben pero no se guardan así; títulos sangrados y años no cuentan.
        assert_eq!(parse("[] x"), (Todo(false), 0, "x"));
        assert_eq!(parse("    # no"), (Text, 0, "    # no"));
        assert_eq!(parse("2024. fue"), (Text, 0, "2024. fue"));
    }

    #[test]
    fn outline_numbers_and_clamps_depth() {
        let got = outline(&[
            (Numbered, 0),
            (Numbered, 3), // sin padre a ese nivel: baja a 1
            (Numbered, 1),
            (Numbered, 0),
            (Text, 0),
            (Bullet, 2), // tras texto no hay padre: 0
            (Numbered, 0),
        ]);
        assert_eq!(got, [(0, 1), (1, 1), (1, 2), (0, 2), (0, 0), (0, 0), (0, 1)]);
    }
}
