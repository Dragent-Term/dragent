//! One long agent reply using every Markdown feature, drawn through the
//! shared conversation renderer in both themes.

use std::cell::RefCell;
use std::collections::HashMap;

use warpui::elements::{
    Align, ClippedScrollable, ConstrainedBox, Container, CrossAxisAlignment, Element, Flex,
    ParentElement, ScrollbarWidth,
};

use super::Preview;
use crate::terminal::render::markdown::render_markdown_agent_document;
use crate::theme::Theme;

const REPLY: &str = r##"# Checkout redirect fix

The payment is now saved **before** navigation, so a declined card no longer
loses the order. This builds on the earlier fix[^1] and keeps the *fallback*
for saved carts — see `src/checkout/payment.ts:42` for the exact spot. ~~Old behaviour~~ gone.

Emoji as written: 👋🏽 🎉 ★ done — plus a flag 🇬🇧 and a family 👨‍👩‍👧 for the text layout.

Inline maths $x^2 + \frac{a}{b}$ and $\sqrt{x}$ here, while the price of $5 and $10 stays plain text. Matrix $\begin{pmatrix} 1 & 2 \\ 3 & 4 \end{pmatrix}$ follows.

$$\int_0^1 x^2 \, dx = \frac{1}{3}$$

```math
\sum_{i=1}^{n} i = \frac{n(n+1)}{2}
```

שלום עולם — this paragraph reads right to left, with English words inside it.

- פריט ראשון עם two words $x=2$ סוף
- פריט שני

$$\begin{cases} x+1 & x > 0 \\ -x & \text{otherwise} \end{cases}$$

> הוא אמר שהמחיר הוא $5 ושהסכום הכולל הוא $10.

```mermaid
flowchart TD
  A[Start] --> B[End]
```

```markdown
# From a markdown fence
Some **rendered** text inside a code block.
```

## What changed

- [x] Save payment before redirect
- [ ] Ask support to re-test declined cards
- [x] Keep the legacy cart path working

1. Read the handler
2. Move the save above the redirect
3. Run the focused tests

- outer point, with a nested list:
  - inner point one
  - inner point two with code:

    ```rust title="src/checkout/payment.rs"
    fn save(order: &Order) -> Result<(), Error> {
        store.save(order)?; // persisted before we ever navigate away
        Ok(())
    }
    ```

> A plain quote with a `code span` and a [link](https://example.com/docs) inside it.

> [!NOTE]
> This note is informational only.

> [!TIP]
> Run the single test file to iterate faster.

> [!IMPORTANT]
> The redirect must stay after the save.

> [!WARNING]
> Legacy carts still take the old path.

> [!CAUTION]
> Do not reorder these two calls.

★ Insight ─────────────────────
The redirect was never the bug; the missing save was. The two-line order
swap is the whole fix — everything else is tests saying so.
───────────────────────────────

## Results

| Check | Area | Result | Notes | Follow-up | Owner |
|---|---|---|---|---|---|
| checkout flow | payments | Pass | Redirect happens after the save, including declined cards | Re-test with a saved declined cart from last month | sam |
| cart fallback | legacy | Pass | Saved carts still open on the summary page | Remove the legacy path once support confirms nobody is on it | alex |
| refunds | payments | Skipped | No refund fixtures in this checkout | Add fixtures when the refund endpoint changes next quarter | sam |
| i18n labels | display | Pass | Long labels wrap inside their column without squeezing siblings | Audit the remaining locales with the longest labels | jo |

| Name | Value |
|---|---|
| build | green |
| tests | 42 passed |

```ts
const order = await store.save(cart); // one long line that wraps inside the block when wrap is on, and scrolls sideways when it is off
redirect(order);
```

    indented code keeps its shape
    second line

First line<br>second line after a break, then some <span>raw inline html</span> shown as text.

<details><summary>Closed fold-out: the long version</summary>

This body stays hidden until the summary is clicked. It can hold **bold**
text, a list:

- one hidden point
- another hidden point

</details>

<details open>
<summary>Open fold-out: already expanded</summary>

This section starts open because the markup says so.

<details open>
<summary>And one inside it</summary>

```sql
select * from orders;
```

</details>

Still inside the outer one.

</details>

<div class="card">
  Raw block HTML is shown as plain text, never dropped.
</div>

---

That is the whole change[^2]. The second note backs the first one.

[^1]: The earlier fix is in `git log` under "save before redirect".
[^2]: Full diff and test output are attached to the turn.
"##;

const CARDS: &str = r##"Here are the numbers first.

```dragent
{"type":"figures","title":"This week","figures":[{"value":"12,480","label":"orders","change":"+8%","direction":"up","good":true,"note":"vs last week"},{"value":"98.2%","label":"on time","change":"-0.4%","direction":"down","good":false},{"value":"3","label":"open tickets"}]}
```

```dragent
{"type":"bar","title":"Sales by month","unit":"k","categories":["Jan","Feb","Mar","Apr","May","Jun"],"series":[{"name":"2025","values":[42,38,51,47,55,49]},{"name":"2026","values":[48,44,58,-6,61,57]}]}
```

```dragent
{"type":"line","title":"Active users","unit":"k","categories":["Week 1","Week 2","Week 3","Week 4","Week 5","Week 6"],"series":[{"name":"Web","values":[12,15,14,19,23,26]},{"name":"Mobile","values":[4,7,null,11,14,18]}]}
```

```dragent
{"type":"table","title":"Release checks","columns":[{"title":"Check","align":"left"},{"title":"Result","align":"center"},{"title":"Seconds","align":"right"}],"rows":[["build","pass","84"],["tests **checkout**","pass","126"],["lint","skipped","0"]]}
```
"##;

const CARDS_LOWER: &str = r##"```dragent
{"type":"steps","title":"Rolling out","items":[{"title":"Save payment before redirect","text":"Done in the handler.","status":"done"},{"title":"Run the focused tests","text":"Two files, still running.","status":"doing"},{"title":"Ask support to re-test declined cards","status":"todo"},{"title":"Remove the legacy cart path","text":"Blocked on the support check.","status":"failed"}]}
```

```dragent
{"type":"callout","tone":"danger","title":"Do not reorder","text":"The save must stay **above** the redirect, or a declined card loses the order."}
```

```dragent
{"type":"compare","title":"How to roll out","options":[{"name":"All at once","recommended":true,"for":["fast, one release"],"against":["harder to undo"]},{"name":"Staged","for":["safer"],"against":["two releases to run"]},{"name":"Behind a flag","for":["instant off switch"],"against":["more code to keep"]}]}
```

```dragent
{"type":"choices","question":"Ship the redirect fix today?","options":["Yes, ship it",{"label":"Wait for support","value":"wait-support"}]}
```

```dragent
{"type":"tabs","tabs":[{"label":"Notes","markdown":"The **redirect** was never the bug.\n\n- the missing save was\n- everything else is tests"},{"label":"Numbers","card":{"type":"figures","figures":[{"value":"2","label":"files changed"},{"value":"42","label":"tests"}]}}]}
```

```dragent
{"type":"calculator","title":"Monthly cost","inputs":[{"name":"users","label":"Users","min":1,"max":500,"step":1,"value":120},{"name":"plan","label":"Plan","kind":"select","options":[{"label":"Team $9","value":9},{"label":"Pro $19","value":19}]}],"results":[{"label":"Each month","formula":"users * plan","prefix":"$","decimals":0},{"label":"Yearly with 10% off","formula":"round(users * plan * 12 * 0.9, 0)","prefix":"$","decimals":0}]}
```

And one that is broken:

```dragent
{"type":"bar","title":"Oops","categories":["Jan"],"series":[{"name":"s","values":[1]},{"name":"t","values":[2]},{"name":"u","values":[3]},{"name":"v","values":[4]},{"name":"w","values":[5]}]}
```
"##;

const CARDS_TAIL: &str = r##"```dragent
{"type":"table","title":"Release checks","columns":[{"title":"Check","align":"left"},{"title":"Result","align":"center"},{"title":"Seconds","align":"right"}],"rows":[["build","pass","84"],["tests **checkout**","pass","126"],["lint","skipped","0"]]}
```

```dragent
{"type":"calculator","title":"Monthly cost","inputs":[{"name":"users","label":"Users","min":1,"max":500,"step":1,"value":120},{"name":"plan","label":"Plan","kind":"select","options":[{"label":"Team $9","value":9},{"label":"Pro $19","value":19}]}],"results":[{"label":"Each month","formula":"users * plan","prefix":"$","decimals":0},{"label":"Yearly with 10% off","formula":"round(users * plan * 12 * 0.9, 0)","prefix":"$","decimals":0}]}
```

And one that is broken:

```dragent
{"type":"bar","title":"Oops","categories":["Jan"],"series":[{"name":"s","values":[1]},{"name":"t","values":[2]},{"name":"u","values":[3]},{"name":"v","values":[4]},{"name":"w","values":[5]}]}
```
"##;

impl Preview {
    pub(super) fn cards_preview(&self, dark: bool, narrow: bool, part: u8) -> Box<dyn Element> {
        let theme = if dark { Theme::dark() } else { Theme::light() };
        let shimmers = RefCell::new(HashMap::new());
        let diagrams = RefCell::new(HashMap::new());
        let context = crate::terminal::render::BlockRenderContext {
            entry_hint: None,
            link_hint: None,
            hovered_link: None,
            dir_hover: Default::default(),
            mouse_states: &self.hovers,
            shimmer_states: &shimmers,
            diagram_states: &diagrams,
            content_width_px: if narrow { 300.0 } else { 850.0 },
            theme,
            mono: self.code,
            dir_sort: Default::default(),
            dir_view: Default::default(),
            feedback_editor: None,
            question_editor: None,
            block_filter_editor: None,
            block_filter_match_index: 0,
            block_divider_enabled: true,
            copied_key: None,
            fixing: None,
        };
        let reply = render_markdown_agent_document(
            match part {
                1 => CARDS_LOWER,
                2 => CARDS_TAIL,
                _ => CARDS,
            },
            43,
            &context,
            theme,
            self.ui,
            self.code,
            true,
        );
        let edge = crate::theme::TERMINAL_PADDING_LEFT;
        let body = Container::new(
            Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_child(reply)
                .finish(),
        )
        .with_padding_left(edge)
        .with_padding_right(edge)
        .with_padding_top(16.0)
        .with_padding_bottom(24.0)
        .with_background_color(theme.content_background())
        .finish();
        let body = ConstrainedBox::new(body)
            .with_width(if narrow { 300.0 + edge * 2.0 } else { 950.0 })
            .finish();
        ClippedScrollable::vertical(
            self.scroll.clone(),
            Align::new(body).top_center().finish(),
            ScrollbarWidth::Auto,
            theme.sub_text().into(),
            theme.main_text().into(),
            theme.content_background().into(),
        )
        .finish()
    }

    pub(super) fn replies_preview(&self, dark: bool) -> Box<dyn Element> {
        let _diagrams = dragent_viewer::terminal::render::markdown_picture::diagrams_open();
        let theme = if dark { Theme::dark() } else { Theme::light() };
        let shimmers = RefCell::new(HashMap::new());
        let diagrams = RefCell::new(HashMap::new());
        let context = crate::terminal::render::BlockRenderContext {
            entry_hint: None,
            link_hint: None,
            hovered_link: None,
            dir_hover: Default::default(),
            mouse_states: &self.hovers,
            shimmer_states: &shimmers,
            diagram_states: &diagrams,
            content_width_px: 850.0,
            theme,
            mono: self.code,
            dir_sort: Default::default(),
            dir_view: Default::default(),
            feedback_editor: None,
            question_editor: None,
            block_filter_editor: None,
            block_filter_match_index: 0,
            block_divider_enabled: true,
            copied_key: None,
            fixing: None,
        };
        let reply =
            render_markdown_agent_document(REPLY, 42, &context, theme, self.ui, self.code, true);
        let body = Container::new(
            Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_child(reply)
                .finish(),
        )
        .with_padding_left(crate::theme::TERMINAL_PADDING_LEFT)
        .with_padding_right(crate::theme::TERMINAL_PADDING_LEFT)
        .with_padding_top(16.0)
        .with_padding_bottom(24.0)
        .with_background_color(theme.content_background())
        .finish();
        let body = ConstrainedBox::new(body).with_width(950.0).finish();
        ClippedScrollable::vertical(
            self.scroll.clone(),
            Align::new(body).top_center().finish(),
            ScrollbarWidth::Auto,
            theme.sub_text().into(),
            theme.main_text().into(),
            theme.content_background().into(),
        )
        .finish()
    }
}
