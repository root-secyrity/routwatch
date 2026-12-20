//! The Topology page: MAP (the evidence tree), HOST (this host's interfaces)
//! and PATH (what is known between this host and the selected target).
use super::network::{glyphs_of, palette, row};
use super::plot::{self, Plot};
use crate::{
    app::App,
    network::{
        host::{HostFacts, Rate},
        topology::{rows, Evidence, MapRow, NodeKind, RouterFacts, TargetFact, Topology},
        view::TopoView,
    },
};
use ratatui::crossterm::event::KeyCode;
use ratatui::{
    layout::Rect,
    style::{Color, Modifier, Style},
    Frame,
};

fn trow(f: &mut Frame, a: &App, r: Rect, y: u16, text: impl Into<String>, c: Color) {
    row(f, r, y, masked(a, text.into()), c)
}

/// `cut` after masking, so a cut never leaves part of a masked address.
fn mcut(a: &App, s: &str, w: usize) -> String {
    cut(&masked(a, s.to_string()), w)
}

/// What the managed CPE reports, reduced to labels and addresses.
pub fn router_facts(a: &App) -> Option<RouterFacts> {
    let s = a.snap.as_ref()?;
    let label = |name: &Option<String>, ip: &Option<String>| {
        name.clone()
            .or_else(|| ip.clone())
            .unwrap_or_else(|| "unnamed".into())
    };
    Some(RouterFacts {
        addr: s.router.parse().ok(),
        name: s.device.name.clone(),
        stale: a.stale() || a.net.replay.is_some(),
        radio: (!s.connection.net_type.is_empty()).then(|| {
            format!(
                "{}  ENDC {}",
                s.connection.net_type,
                super::tabs::nr_link(s, usize::MAX)
            )
        }),
        operator: (!s.plmn.name.is_empty()).then(|| s.plmn.name.clone()),
        wireless: s
            .clients
            .iter()
            .map(|c| (label(&c.name, &c.ip), c.ip.clone()))
            .collect(),
        wired: s.wired_hosts.as_ref().map(|v| {
            v.iter()
                .map(|c| (label(&c.name, &c.ip), c.ip.clone()))
                .collect()
        }),
    })
}

fn targets(a: &App) -> Vec<TargetFact> {
    let mut v: Vec<TargetFact> = Vec::new();
    for s in a.net.latest() {
        if !v.iter().any(|t| t.host == s.target.host) {
            v.push(TargetFact {
                host: s.target.host.clone(),
                last: Some(s.outcome.label()),
            })
        }
    }
    if let Some(k) = a.net.key() {
        if !v.iter().any(|t| t.host == k.target.host) {
            v.push(TargetFact {
                host: k.target.host.clone(),
                last: None,
            })
        }
    }
    v.sort_by(|x, y| x.host.cmp(&y.host));
    v
}

/// `text` with the router address replaced by what the header shows for it
/// (`hidden` when the address is masked), so a masked screen never prints it.
fn masked(a: &App, text: String) -> String {
    match a.snap.as_ref() {
        Some(s) if a.hide_router && !s.router.is_empty() => {
            text.replace(&s.router, super::tabs::router_shown(a, s))
        }
        _ => text,
    }
}

pub fn model(a: &App) -> Topology {
    Topology::build(a.net.host.as_ref(), router_facts(a).as_ref(), &targets(a))
}

/// Groups open when the owner opened them. A group the owner never touched
/// opens when its rows still fit the height drawn last time, in map order,
/// so a short terminal starts with the large groups closed and counted.
fn open_rule(a: &App, t: &Topology) -> impl Fn(&str, usize) -> bool {
    let owner = a.net.topo.open.clone();
    let room = a.net.topo.room.get().max(1);
    let decided = |id: &str| owner.get(id).copied();
    let closed = rows(t, &|id, _| decided(id).unwrap_or(false), false).len();
    let mut used = closed;
    let mut auto = std::collections::BTreeSet::new();
    for (i, n) in t.nodes.iter().enumerate() {
        if n.kind == NodeKind::Group && decided(&n.id).is_none() {
            let k = t.children(i).count();
            if used + k <= room {
                used += k;
                auto.insert(n.id.clone());
            }
        }
    }
    move |id: &str, _n: usize| owner.get(id).copied().unwrap_or(auto.contains(id))
}

pub fn map_rows(a: &App, t: &Topology) -> Vec<MapRow> {
    rows(t, &open_rule(a, t), a.graph.is_ascii())
}

fn selected_index(a: &App, t: &Topology, r: &[MapRow]) -> usize {
    a.net
        .topo
        .selected
        .as_deref()
        .and_then(|id| t.find(id))
        .and_then(|n| r.iter().position(|x| x.node == n))
        .unwrap_or(0)
}

/// Keys of the Topology page. `true` when the key was used.
pub fn topo_key(a: &mut App, code: KeyCode) -> bool {
    let view = a.net.topo.view;
    match code {
        KeyCode::Char('z') => a.net.topo.view = view.next(),
        KeyCode::Char('b') => a.net.topo.legend = !a.net.topo.legend,
        KeyCode::Up | KeyCode::Char('k') | KeyCode::Down | KeyCode::Char('j') => {
            let by: isize = if matches!(code, KeyCode::Up | KeyCode::Char('k')) {
                -1
            } else {
                1
            };
            if view == TopoView::Host {
                let n = a.net.host.as_ref().map_or(0, |h| h.interfaces.len());
                a.net.topo.iface = a
                    .net
                    .topo
                    .iface
                    .saturating_add_signed(by)
                    .min(n.saturating_sub(1));
            } else {
                let t = model(a);
                let r = map_rows(a, &t);
                let i = selected_index(a, &t, &r)
                    .saturating_add_signed(by)
                    .min(r.len().saturating_sub(1));
                a.net.topo.selected = r.get(i).map(|x| t.nodes[x.node].id.clone());
            }
        }
        KeyCode::Char(' ') if view == TopoView::Map => {
            let t = model(a);
            let r = map_rows(a, &t);
            let i = selected_index(a, &t, &r);
            let Some(x) = r.get(i) else { return true };
            let node = &t.nodes[x.node];
            if node.kind == NodeKind::Group {
                let now = x.hidden.is_none();
                a.net.topo.open.insert(node.id.clone(), !now);
            }
        }
        KeyCode::Backspace if view == TopoView::Map => {
            let t = model(a);
            let r = map_rows(a, &t);
            let i = selected_index(a, &t, &r);
            if let Some(p) = r.get(i).and_then(|x| t.nodes[x.node].parent) {
                a.net.topo.selected = Some(t.nodes[p].id.clone());
            }
        }
        KeyCode::Char('g') if view == TopoView::Path => {
            let Some(host) = a.net.key().map(|k| k.target.host.clone()) else {
                return true;
            };
            if let Err(e) = a.net.trace(&host) {
                a.net.topo.trace = Some((host, Err(e)));
            }
        }
        KeyCode::Char('<') | KeyCode::Char('>') if view == TopoView::Map => {
            layer_step(a, code == KeyCode::Char('<'))
        }
        KeyCode::Enter if matches!(view, TopoView::Map | TopoView::Host) => {
            a.net.topo.detail = !a.net.topo.detail
        }
        KeyCode::Char('r') if view == TopoView::Host => a.net.topo.reread = true,
        KeyCode::Char('n') if view == TopoView::Path => {
            a.net.cycle(false);
            a.net.topo.segment = 0;
        }
        KeyCode::Char('<') | KeyCode::Char('>') if view == TopoView::Path => {
            let n = path_segments(a).len();
            let s = a.net.topo.segment.min(n.saturating_sub(1));
            a.net.topo.segment = if code == KeyCode::Char('<') {
                s.saturating_sub(1)
            } else {
                (s + 1).min(n.saturating_sub(1))
            };
        }
        KeyCode::Char('x') if a.net.topo.tracing.is_some() => a.net.cancel_trace(),
        KeyCode::Char('x') if view == TopoView::Path => a.note("no trace is running"),
        _ => return false,
    }
    a.net.revision += 1;
    true
}

fn ev_color(a: &App, e: Evidence) -> Color {
    let t = &a.theme;
    match e {
        Evidence::Observed | Evidence::Measured => t.ok,
        Evidence::RouterReported => t.value,
        Evidence::Logical => t.accent,
        Evidence::Unverified | Evidence::Stale => t.warn,
        Evidence::Unavailable => t.dim,
    }
}

fn glyph(k: NodeKind, ascii: bool) -> &'static str {
    if ascii {
        return match k {
            NodeKind::Host => "@",
            NodeKind::Group => "+",
            NodeKind::Cpe => "#",
            _ => "*",
        };
    }
    match k {
        NodeKind::Host => "◉",
        NodeKind::Interface => "▣",
        NodeKind::Gateway => "◆",
        NodeKind::Cpe => "■",
        NodeKind::Radio => "▲",
        NodeKind::Operator => "◈",
        NodeKind::Group => "▸",
        NodeKind::Target => "◎",
        _ => "•",
    }
}

fn cut(s: &str, w: usize) -> String {
    if s.chars().count() <= w {
        s.to_string()
    } else if w > 1 {
        s.chars().take(w - 1).collect::<String>() + "…"
    } else {
        String::new()
    }
}

fn header(f: &mut Frame, r: Rect, a: &App, extra: &str) {
    let t = &a.theme;
    let views = [TopoView::Map, TopoView::Host, TopoView::Path]
        .iter()
        .map(|v| {
            if *v == a.net.topo.view {
                format!("[{}]", v.label())
            } else {
                format!(" {} ", v.label())
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    let age = a
        .net
        .host
        .as_ref()
        .map_or("host tables not read".into(), |h| {
            format!(
                "host read {}",
                crate::signal_history::local_clock_ms(h.at_ms)
            )
        });
    trow(
        f,
        a,
        r,
        0,
        mcut(
            a,
            &format!(" Topology {views}  z view  b legend   {age}{extra}"),
            r.width.into(),
        ),
        t.accent,
    );
}

pub fn draw(f: &mut Frame, r: Rect, a: &App) {
    if r.height < 4 || r.width < 20 {
        return;
    }
    match a.net.topo.view {
        TopoView::Map if r.width >= 120 => map_wide(f, r, a),
        TopoView::Map => map(f, r, a),
        TopoView::Host => host(f, r, a),
        TopoView::Path => path(f, r, a),
    }
    if a.net.topo.legend {
        legend(f, r, a);
    }
}

fn legend(f: &mut Frame, r: Rect, a: &App) {
    let t = &a.theme;
    let h = (Evidence::ALL.len() as u16 + 2).min(r.height);
    let w = r.width.min(78);
    let area = Rect::new(r.x + r.width - w, r.y + 1, w, h.min(r.height - 1));
    f.render_widget(ratatui::widgets::Clear, area);
    let inner = super::tabs::panel("EVIDENCE".into(), &a.theme).inner(area);
    f.render_widget(super::tabs::panel("EVIDENCE".into(), &a.theme), area);
    for (i, e) in Evidence::ALL.iter().enumerate() {
        if i as u16 >= inner.height {
            break;
        }
        let line = format!("{:<12}{}", e.label(), e.meaning());
        trow(
            f,
            a,
            inner,
            i as u16,
            mcut(a, &line, inner.width.into()),
            ev_color(a, *e),
        );
    }
    let _ = t;
}

fn map(f: &mut Frame, r: Rect, a: &App) {
    let t = &a.theme;
    let topo = model(a);
    let wide = r.width >= 120;
    let detail_w: u16 = match r.width {
        160.. => 44,
        120.. => 36,
        _ => 0,
    };
    let list = Rect::new(
        r.x,
        r.y + 2,
        r.width - detail_w,
        r.height.saturating_sub(if wide { 3 } else { 6 }),
    );
    a.net.topo.room.set(list.height.into());
    let rows = map_rows(a, &topo);
    let sel = selected_index(a, &topo, &rows);
    let n = rows.len();
    let h = usize::from(list.height).max(1);
    let start = if n <= h {
        0
    } else {
        sel.saturating_sub(h / 2).min(n - h)
    };
    let shown = if n > h {
        format!(" rows {}-{} of {n} ", start + 1, (start + h).min(n))
    } else {
        String::new()
    };
    header(f, r, a, "");
    trow(
        f,
        a,
        r,
        1,
        mcut(
            a,
            &format!("{shown} Up/Down select  Space open/close  Backspace parent"),
            r.width.into(),
        ),
        t.dim,
    );
    if !shown.is_empty() {
        f.buffer_mut().set_stringn(
            r.x,
            r.y + 1,
            &shown,
            shown.len(),
            Style::default().fg(t.warn),
        );
    }
    let chain = topo.path_to(rows.get(sel).map_or(0, |x| x.node));
    let ascii = a.graph.is_ascii();
    for (k, mr) in rows.iter().enumerate().skip(start).take(h) {
        let node = &topo.nodes[mr.node];
        let y = list.y + (k - start) as u16;
        let count = match mr.hidden {
            Some((v, total)) => format!(" {v}/{total} shown"),
            None if node.kind == NodeKind::Group => {
                let k = topo.children(mr.node).count();
                format!(" {k}/{k}")
            }
            None => String::new(),
        };
        let g = if node.kind == NodeKind::Group && mr.hidden.is_none() && !ascii {
            "▾"
        } else {
            glyph(node.kind, ascii)
        };
        let ev = format!("[{}]", node.evidence.label());
        let body = format!("{}{g} {}{count}  {}", mr.prefix, node.label, node.detail);
        let room = usize::from(list.width).saturating_sub(ev.chars().count() + 2);
        let text = format!("{:<room$}  {ev}", mcut(a, &body, room));
        let mut style = Style::default().fg(if chain.contains(&mr.node) {
            t.accent
        } else {
            t.fg
        });
        if k == sel {
            style = style.add_modifier(Modifier::REVERSED);
        }
        f.buffer_mut()
            .set_stringn(list.x, y, &text, list.width.into(), style);
        let ex = list.x + list.width - ev.chars().count() as u16;
        f.buffer_mut().set_stringn(
            ex,
            y,
            &ev,
            ev.len(),
            Style::default().fg(ev_color(a, node.evidence)),
        );
    }
    let Some(x) = rows.get(sel) else { return };
    let node = &topo.nodes[x.node];
    let lines = [
        format!("{} · {}", node.label, kind_label(node.kind)),
        node.detail.clone(),
        format!("evidence: {}", node.evidence.label()),
        node.evidence.meaning().to_string(),
        if node.note.is_empty() {
            String::new()
        } else {
            format!("via: {}", node.note)
        },
    ];
    let pane = if wide {
        let area = Rect::new(
            r.x + r.width - detail_w,
            r.y + 2,
            detail_w,
            7.min(r.height.saturating_sub(3)),
        );
        let p = super::tabs::panel("SELECTED".into(), &a.theme);
        let inner = p.inner(area);
        f.render_widget(p, area);
        let below = Rect::new(
            area.x,
            area.bottom(),
            detail_w,
            (Evidence::ALL.len() as u16 + 2).min(r.bottom().saturating_sub(area.bottom())),
        );
        if below.height >= 3 {
            let p = super::tabs::panel("EVIDENCE ON THE MAP".into(), &a.theme);
            let inner = p.inner(below);
            f.render_widget(p, below);
            for (k, e) in Evidence::ALL.iter().enumerate() {
                if k as u16 >= inner.height {
                    break;
                }
                let count = topo.nodes.iter().filter(|n| n.evidence == *e).count();
                trow(
                    f,
                    a,
                    inner,
                    k as u16,
                    format!(" {:<12}{count:>4}", e.label()),
                    if count == 0 { t.dim } else { ev_color(a, *e) },
                );
            }
        }
        // A tall terminal shows how the selection is reached: each hop of
        // the chain from the root with the evidence of its edge, and what
        // hangs below it. Only nodes already on the map appear.
        let rest = Rect::new(
            area.x,
            below.bottom(),
            detail_w,
            r.bottom().saturating_sub(below.bottom()),
        );
        if below.height >= 3 && rest.height >= 5 {
            let p = super::tabs::panel("PATH TO SELECTED".into(), &a.theme);
            let inner = p.inner(rest);
            f.render_widget(p, rest);
            let mut lines: Vec<(String, ratatui::style::Color)> = chain
                .iter()
                .enumerate()
                .map(|(d, &i)| {
                    let n = &topo.nodes[i];
                    (
                        format!(
                            " {}{}  [{}]",
                            "  ".repeat(d.min(6)),
                            n.label,
                            n.evidence.label()
                        ),
                        if i == x.node { t.value } else { t.fg },
                    )
                })
                .collect();
            let below_sel = topo.children(x.node).count();
            if below_sel > 0 {
                lines.push((format!(" {below_sel} below the selection"), t.dim));
            }
            for (k, (l, c)) in lines.iter().enumerate().take(inner.height.into()) {
                trow(f, a, inner, k as u16, mcut(a, l, inner.width.into()), *c);
            }
        }
        inner
    } else {
        Rect::new(r.x, r.y + r.height.saturating_sub(4), r.width, 4)
    };
    for (i, l) in lines.iter().filter(|l| !l.is_empty()).enumerate() {
        if i as u16 >= pane.height {
            break;
        }
        let c = if i == 2 {
            ev_color(a, node.evidence)
        } else if i == 0 {
            t.value
        } else {
            t.dim
        };
        trow(
            f,
            a,
            pane,
            i as u16,
            mcut(a, &format!(" {l}"), pane.width.into()),
            c,
        );
    }
}

/// The column of a node on the layered map: host > interfaces > gateways >
/// router > access > upstream. A target hangs below the host, a neighbour
/// below the gateways, the client groups below the radio access.
pub fn layer_of(k: NodeKind) -> usize {
    match k {
        NodeKind::Host | NodeKind::Target => 0,
        NodeKind::Interface => 1,
        NodeKind::Gateway | NodeKind::Neighbor => 2,
        NodeKind::Cpe => 3,
        NodeKind::Radio | NodeKind::Group | NodeKind::WiredClient | NodeKind::WirelessClient => 4,
        NodeKind::Operator => 5,
    }
}

fn box_title(k: NodeKind) -> &'static str {
    match k {
        NodeKind::Host => "HOST",
        NodeKind::Target => "TARGET",
        NodeKind::Interface => "IFACE",
        NodeKind::Gateway => "GATEWAY",
        NodeKind::Neighbor => "NEIGHBOUR",
        NodeKind::Cpe => "ROUTER",
        NodeKind::Radio => "RADIO",
        NodeKind::Group => "CLIENTS",
        NodeKind::WiredClient | NodeKind::WirelessClient => "CLIENT",
        NodeKind::Operator => "OPERATOR",
    }
}

/// The one-letter evidence tag of a connector, `[M R O L ? S]`.
fn tag(e: Evidence) -> &'static str {
    match e {
        Evidence::Measured => "[M]",
        Evidence::RouterReported => "[R]",
        Evidence::Observed => "[O]",
        Evidence::Logical => "[L]",
        Evidence::Unverified => "[?]",
        Evidence::Stale => "[S]",
        Evidence::Unavailable => "[-]",
    }
}

/// Horizontal and vertical strokes of a connector by evidence: measured is
/// heavy, router and OS facts are plain, logical is dotted, unverified is
/// dashed, stale alternates.
fn strokes(e: Evidence, ascii: bool) -> (char, char) {
    if ascii {
        return match e {
            Evidence::Measured => ('=', '|'),
            Evidence::Logical | Evidence::Unverified => ('.', ':'),
            Evidence::Stale => ('-', ':'),
            _ => ('-', '|'),
        };
    }
    match e {
        Evidence::Measured => ('━', '┃'),
        Evidence::Logical => ('┄', '┆'),
        Evidence::Unverified => ('╌', '╎'),
        Evidence::Stale => ('╴', '╷'),
        Evidence::Unavailable => (' ', ' '),
        _ => ('─', '│'),
    }
}

/// `<` and `>` on MAP: the selection moves to the nearest layer before or
/// after its own, onto the node closest to its row on the layered map.
pub fn layer_step(a: &mut App, back: bool) {
    let t = model(a);
    let placed = map_layers(&t, 4);
    let cur = a
        .net
        .topo
        .selected
        .as_deref()
        .and_then(|id| t.find(id))
        .map(|n| {
            if placed.iter().any(|p| p.0 == n) {
                n
            } else {
                t.nodes[n].parent.unwrap_or(0)
            }
        })
        .unwrap_or(0);
    let Some(&(_, col, y)) = placed.iter().find(|p| p.0 == cur) else {
        return;
    };
    let target = placed
        .iter()
        .filter(|p| if back { p.1 < col } else { p.1 > col })
        .min_by_key(|p| (p.1.abs_diff(col), p.2.abs_diff(y)));
    if let Some(p) = target {
        a.net.topo.selected = Some(t.nodes[p.0].id.clone());
    }
}

/// INSPECTOR of the selected node: everything the map knows about it,
/// wrapped, with how it is known and why.
fn map_detail(f: &mut Frame, area: Rect, a: &App, topo: &Topology, sel: usize) {
    let t = &a.theme;
    let n = &topo.nodes[sel];
    let p = super::tabs::panel(format!("INSPECTOR · {}", n.label.to_uppercase()), &a.theme);
    let inner = p.inner(area);
    f.render_widget(p, area);
    let w = usize::from(inner.width).saturating_sub(2).max(8);
    let mut lines: Vec<(String, Color)> =
        vec![(format!(" {} · {}", node_title(topo, sel), n.label), t.value)];
    let mut wrap = |label: &str, text: &str, c: Color| {
        let mut cur = format!(" {label:<9}");
        for word in text.split_whitespace() {
            if cur.chars().count() + word.chars().count() + 1 > w {
                lines.push((cur, c));
                cur = " ".repeat(10);
            }
            cur.push_str(word);
            cur.push(' ');
        }
        lines.push((cur, c));
    };
    if !n.detail.is_empty() {
        wrap("detail", &n.detail, t.fg);
    }
    wrap(
        "evidence",
        &format!(
            "{} {}: {}",
            tag(n.evidence),
            n.evidence.label(),
            n.evidence.meaning()
        ),
        ev_color(a, n.evidence),
    );
    if !n.note.is_empty() {
        wrap("why", &n.note, t.fg);
    }
    wrap(
        "parent",
        &n.parent.map_or("none (a root of the map)".into(), |p| {
            topo.nodes[p].label.clone()
        }),
        t.dim,
    );
    let kids = topo.children(sel).count();
    if kids > 0 {
        wrap(
            "holds",
            &format!(
                "{kids} node{}{}",
                if kids == 1 { "" } else { "s" },
                if n.kind == NodeKind::Group {
                    " · Space expands the group"
                } else {
                    ""
                }
            ),
            t.dim,
        );
    }
    for (k, (l, c)) in lines
        .into_iter()
        .take(usize::from(inner.height))
        .enumerate()
    {
        trow(f, a, inner, k as u16, mcut(a, &l, inner.width.into()), c);
    }
}

/// The column of a node; a group takes the column of what it holds.
fn node_layer(t: &Topology, i: usize) -> usize {
    let n = &t.nodes[i];
    if n.kind == NodeKind::Group {
        if let Some(c) = t.children(i).next() {
            return layer_of(t.nodes[c].kind);
        }
    }
    layer_of(n.kind)
}

fn node_title(t: &Topology, i: usize) -> &'static str {
    let n = &t.nodes[i];
    match (n.kind, t.children(i).next().map(|c| t.nodes[c].kind)) {
        (NodeKind::Group, Some(NodeKind::Target)) => "TARGET",
        (NodeKind::Group, Some(NodeKind::Neighbor)) => "NEIGHBOUR",
        (k, _) => box_title(k),
    }
}

/// Where each map node sits: column, first row, box index.
struct Placed {
    node: usize,
    col: usize,
    y: u16,
}

/// Place the nodes of the layered map. Clients stay inside their group box
/// (the inventory lists them), so a hundred clients never become a hundred
/// boxes. Each node takes the first free slot in its column at or below its
/// parent, so a child reads beside its parent.
pub fn map_layers(t: &Topology, box_h: u16) -> Vec<(usize, usize, u16)> {
    let mut next = [0u16; 6];
    let mut out: Vec<Placed> = Vec::new();
    fn walk(t: &Topology, i: usize, box_h: u16, next: &mut [u16; 6], out: &mut Vec<Placed>) {
        let n = &t.nodes[i];
        let inside_group = n.parent.is_some_and(|p| t.nodes[p].kind == NodeKind::Group);
        if !inside_group {
            let col = node_layer(t, i);
            let parent = n
                .parent
                .and_then(|p| out.iter().find(|x| x.node == p))
                .map(|x| (x.col, x.y));
            let mut y = match parent {
                Some((pc, py)) if pc == col => py + box_h + 1,
                Some((_, py)) => py,
                None => 0,
            };
            // A connector that skips columns runs on the child's row, so
            // that row must be free in every column it crosses.
            let from = parent.map_or(col, |(pc, _)| (pc + 1).min(col));
            for slot in next.iter().take(col + 1).skip(from) {
                y = y.max(*slot);
            }
            for slot in next.iter_mut().take(col).skip(from) {
                *slot = (*slot).max(y + 2);
            }
            next[col] = y + box_h + 1;
            out.push(Placed { node: i, col, y });
        }
        let kids: Vec<usize> = t.children(i).collect();
        for k in kids {
            walk(t, k, box_h, next, out);
        }
    }
    for (i, n) in t.nodes.iter().enumerate() {
        if n.parent.is_none() {
            walk(t, i, box_h, &mut next, &mut out);
        }
    }
    out.into_iter().map(|p| (p.node, p.col, p.y)).collect()
}

/// MAP A from 120 columns: the layered node map with evidence-tagged
/// orthogonal connectors, the path to the selection and the legend; from
/// 40 rows the selection's relationships and the client inventory below.
fn map_wide(f: &mut Frame, r: Rect, a: &App) {
    use ratatui::widgets::{Block, BorderType, Borders};
    let t = &a.theme;
    let topo = model(a);
    let ascii = a.graph.is_ascii();
    header(f, r, a, &clients_summary(&topo));
    let below = if r.height >= 35 && r.width >= 140 {
        14
    } else {
        0
    };
    // Enter opens the inspector; a 200x50 terminal has room to keep it open.
    let inspect = a.net.topo.detail || (r.width >= 190 && r.height >= 44);
    let side_insp = if inspect && below == 0 {
        44.min(r.width / 3)
    } else {
        0
    };
    let area = Rect::new(
        r.x,
        r.y + 1,
        r.width - side_insp,
        r.height.saturating_sub(1 + below),
    );
    let title = "TOPOLOGY · layered: host > interfaces > gateways > router > access > upstream";
    let block = super::tabs::panel(title.into(), &a.theme);
    let inner = block.inner(area);
    f.render_widget(block, area);
    if inner.height < 6 {
        return;
    }
    // Boxes widen with the terminal so labels are not cut where room exists.
    let gap = if inner.width >= 180 { 9u16 } else { 7 };
    let bw = ((inner.width.saturating_sub(2 + 5 * gap)) / 6).clamp(12, 34);
    let col_x = |c: usize| inner.x + 1 + c as u16 * (bw + gap);
    let plot_h = inner.height.saturating_sub(4);
    // Two lines per box when they fit, else the label alone.
    let mut box_h = 4u16;
    let mut placed = map_layers(&topo, box_h);
    if placed.iter().any(|p| p.2 + box_h > plot_h) {
        box_h = 3;
        placed = map_layers(&topo, box_h);
    }
    a.net.topo.room.set(placed.len());
    let sel_node = a
        .net
        .topo
        .selected
        .as_deref()
        .and_then(|id| topo.find(id))
        // A client lives inside its group box: the box is the selection.
        .map(|n| {
            if placed.iter().any(|p| p.0 == n) {
                n
            } else {
                topo.nodes[n].parent.unwrap_or(0)
            }
        })
        .unwrap_or(0);
    // Scroll so the selected box is on screen.
    let sel_y = placed.iter().find(|p| p.0 == sel_node).map_or(0, |p| p.2);
    let off = (sel_y + box_h).saturating_sub(plot_h);
    let visible = |y: u16| y >= off && y - off + box_h <= plot_h;
    let pos = |node: usize| placed.iter().find(|p| p.0 == node).copied();
    let chain = topo.path_to(sel_node);
    let buf = f.buffer_mut();
    let put = |buf: &mut ratatui::buffer::Buffer, x: u16, y: u16, s: &str, c: Color| {
        if x < inner.right() && y < inner.y + plot_h {
            buf.set_stringn(
                x,
                y,
                s,
                usize::from(inner.right() - x),
                Style::default().fg(c),
            );
        }
    };
    // Connectors first, then their tags, boxes over them.
    let mut tags: Vec<(u16, u16, &str, Color)> = Vec::new();
    for &(node, col, y) in &placed {
        let n = &topo.nodes[node];
        let Some(p) = n.parent.and_then(pos) else {
            continue;
        };
        if !visible(y) || !visible(p.2) {
            continue;
        }
        let (h, v) = strokes(n.evidence, ascii);
        // The path to the selection keeps its evidence colour; the other
        // connectors step back.
        let on_chain = chain.contains(&node) && n.parent.is_some_and(|p| chain.contains(&p));
        let c = if on_chain {
            ev_color(a, n.evidence)
        } else {
            t.dim
        };
        let cy = inner.y + y - off + 1;
        let py = inner.y + p.2 - off + 1;
        if p.1 == col {
            // Below its parent in the same column (a target under the host).
            let x = col_x(col) + 2;
            for yy in inner.y + p.2 - off + box_h..inner.y + y - off {
                put(buf, x, yy, &v.to_string(), c);
            }
            tags.push((x + 2, inner.y + y - off - 1, tag(n.evidence), c));
            continue;
        }
        // Out of the parent, down the first gap, along the child's row.
        let from = col_x(p.1) + bw;
        let to = col_x(col).saturating_sub(1);
        let mid = from + gap / 2;
        for x in from..=to {
            let yy = if x <= mid { py } else { cy };
            put(buf, x, yy, &h.to_string(), c);
        }
        if py != cy {
            for yy in py.min(cy)..=py.max(cy) {
                put(buf, mid, yy, &v.to_string(), c);
            }
        }
        // The tag sits on the segment that enters the child, drawn after
        // every line so a crossing never covers it.
        tags.push((to.saturating_sub(3), cy, tag(n.evidence), c));
    }
    for (x, y, s, c) in tags {
        put(buf, x, y, s, c);
    }
    let mut hidden = 0usize;
    for &(node, col, y) in &placed {
        if !visible(y) {
            hidden += 1;
            continue;
        }
        let n = &topo.nodes[node];
        let rect = Rect::new(col_x(col), inner.y + y - off, bw, box_h);
        let selected = node == sel_node;
        let on_path = chain.contains(&node);
        let mut b = Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(if selected {
                t.accent
            } else if on_path {
                t.value
            } else {
                t.border
            }))
            // A group carries its count in the title, so a short box keeps it.
            .title(format!(
                "{}{}{}",
                if selected { ">" } else { "" },
                node_title(&topo, node),
                if n.kind == NodeKind::Group {
                    format!(" {}", topo.children(node).count())
                } else {
                    String::new()
                }
            ));
        if selected || n.kind == NodeKind::Host {
            b = b.border_type(if ascii {
                BorderType::Plain
            } else {
                BorderType::Thick
            });
        } else if matches!(n.evidence, Evidence::Logical | Evidence::Unverified) && !ascii {
            b = b.border_type(BorderType::Rounded);
        }
        let ib = b.inner(rect);
        f.render_widget(ratatui::widgets::Clear, rect);
        f.render_widget(b, rect);
        let second = if n.kind == NodeKind::Group {
            format!("{} listed · Space expand", topo.children(node).count())
        } else {
            n.detail.clone()
        };
        trow(f, a, ib, 0, mcut(a, &n.label, ib.width.into()), t.fg);
        if ib.height > 1 {
            trow(f, a, ib, 1, mcut(a, &second, ib.width.into()), t.dim);
        }
    }
    let path: Vec<String> = chain.iter().map(|&i| topo.nodes[i].label.clone()).collect();
    let mut foot = format!(" path to selection {}", path.join(" > "));
    if hidden > 0 {
        foot.push_str(&format!("   · {hidden} more nodes off screen (↑/↓)"));
    }
    trow(
        f,
        a,
        inner,
        inner.height - 2,
        mcut(a, &foot, inner.width.into()),
        t.accent,
    );
    let s = &topo.nodes[sel_node];
    let picked = if s.detail.is_empty() {
        format!(" selected {} · {}", s.label, s.evidence.label())
    } else {
        format!(
            " selected {} · {} · {}",
            s.label,
            s.detail,
            s.evidence.label()
        )
    };
    trow(
        f,
        a,
        inner,
        inner.height - 3,
        mcut(a, &picked, inner.width.into()),
        t.value,
    );
    let legend = if ascii {
        " = measured  - router/OS  . logical/unverified  : stale  [M R O L ? S] evidence tag"
    } else {
        " ━ measured  ─ router/OS  ┄ logical  ╌ unverified  ╴ stale  [M R O L ? S] evidence tag"
    };
    row(f, inner, inner.height - 1, legend, t.dim);
    if side_insp > 0 {
        let sr = Rect::new(r.right() - side_insp, r.y + 1, side_insp, r.height - 1);
        map_detail(f, sr, a, &topo, sel_node);
    }
    if below > 0 {
        let low = Rect::new(r.x, r.bottom() - below, r.width, below);
        if inspect && low.width >= 180 {
            let third = low.width / 3;
            relationships(
                f,
                Rect::new(low.x, low.y, third, low.height),
                a,
                &topo,
                sel_node,
            );
            map_detail(
                f,
                Rect::new(low.x + third + 1, low.y, third - 1, low.height),
                a,
                &topo,
                sel_node,
            );
            client_inventory(
                f,
                Rect::new(
                    low.x + 2 * third + 1,
                    low.y,
                    low.width - 2 * third - 1,
                    low.height,
                ),
                a,
                &topo,
                sel_node,
            );
        } else {
            let half = low.width / 2;
            relationships(
                f,
                Rect::new(low.x, low.y, half, low.height),
                a,
                &topo,
                sel_node,
            );
            let rr = Rect::new(low.x + half + 1, low.y, low.width - half - 1, low.height);
            if inspect {
                map_detail(f, rr, a, &topo, sel_node);
            } else {
                client_inventory(f, rr, a, &topo, sel_node);
            }
        }
    }
}

/// `router lists 8 clients · wifi 5 GHz 3 · ...` for the header.
fn clients_summary(t: &Topology) -> String {
    let groups: Vec<(String, usize)> = t
        .nodes
        .iter()
        .enumerate()
        .filter(|(i, n)| n.kind == NodeKind::Group && node_title(t, *i) == "CLIENTS")
        .map(|(i, n)| {
            (
                n.label.split(" × ").next().unwrap_or("").to_string(),
                t.children(i).count(),
            )
        })
        .collect();
    let total: usize = groups.iter().map(|g| g.1).sum();
    if total == 0 {
        return String::new();
    }
    let parts: Vec<String> = groups.iter().map(|(l, k)| format!("{l} {k}")).collect();
    format!("   router lists {total} clients · {}", parts.join(" · "))
}

/// The selection's parent and children with the evidence of each edge and
/// why it is believed.
fn relationships(f: &mut Frame, area: Rect, a: &App, topo: &Topology, sel: usize) {
    let t = &a.theme;
    let n = &topo.nodes[sel];
    let p = super::tabs::panel(
        format!("RELATIONSHIPS OF {}", n.label.to_uppercase()),
        &a.theme,
    );
    let inner = p.inner(area);
    f.render_widget(p, area);
    trow(
        f,
        a,
        inner,
        0,
        "     related node       evidence         why",
        t.dim,
    );
    let mut rel: Vec<(usize, Evidence, String)> = Vec::new();
    if let Some(pi) = n.parent {
        rel.push((pi, n.evidence, n.note.clone()));
    }
    for c in topo.children(sel) {
        let cn = &topo.nodes[c];
        rel.push((c, cn.evidence, cn.note.clone()));
    }
    if rel.is_empty() {
        trow(f, a, inner, 1, " no related node on the map", t.dim);
    }
    for (k, (i, e, why)) in rel
        .iter()
        .enumerate()
        .take(usize::from(inner.height.saturating_sub(1)))
    {
        let why = if why.is_empty() {
            e.meaning().to_string()
        } else {
            why.clone()
        };
        let line = format!(
            " {} {:<18} {:<16} {}",
            tag(*e),
            cut(&topo.nodes[*i].label, 18),
            e.label(),
            why
        );
        trow(
            f,
            a,
            inner,
            k as u16 + 1,
            mcut(a, &line, inner.width.into()),
            ev_color(a, *e),
        );
    }
}

/// The clients of the selected group, or of every group when the selection
/// is not a group: name, address, link and state, with visible and total
/// counts.
fn client_inventory(f: &mut Frame, area: Rect, a: &App, topo: &Topology, sel: usize) {
    let t = &a.theme;
    let groups: Vec<usize> =
        if topo.nodes[sel].kind == NodeKind::Group && node_title(topo, sel) == "CLIENTS" {
            vec![sel]
        } else {
            topo.nodes
                .iter()
                .enumerate()
                .filter(|(i, n)| n.kind == NodeKind::Group && node_title(topo, *i) == "CLIENTS")
                .map(|(i, _)| i)
                .collect()
        };
    let scope = if groups.len() == 1 {
        topo.nodes[groups[0]]
            .label
            .split(" × ")
            .next()
            .unwrap_or("")
            .to_string()
    } else {
        "all groups".into()
    };
    let p = super::tabs::panel(
        format!("CLIENT INVENTORY · {scope} · router reported"),
        &a.theme,
    );
    let inner = p.inner(area);
    f.render_widget(p, area);
    let is_client = |n: &crate::network::topology::Node| {
        matches!(n.kind, NodeKind::WiredClient | NodeKind::WirelessClient)
    };
    let clients: Vec<usize> = groups
        .iter()
        .flat_map(|&g| topo.children(g))
        .filter(|&c| is_client(&topo.nodes[c]))
        .collect();
    let total: usize = topo
        .nodes
        .iter()
        .filter(|n| matches!(n.kind, NodeKind::WiredClient | NodeKind::WirelessClient))
        .count();
    trow(
        f,
        a,
        inner,
        0,
        " name               address / detail",
        t.dim,
    );
    let room = usize::from(inner.height.saturating_sub(2));
    for (k, &c) in clients.iter().take(room).enumerate() {
        let n = &topo.nodes[c];
        let line = format!(" {:<18} {}", cut(&n.label, 18), n.detail);
        trow(
            f,
            a,
            inner,
            k as u16 + 1,
            mcut(a, &line, inner.width.into()),
            t.fg,
        );
    }
    if clients.is_empty() {
        trow(f, a, inner, 1, " the router lists no client here", t.dim);
    }
    trow(
        f,
        a,
        inner,
        inner.height.saturating_sub(1),
        format!(
            " {} of {} in {scope} · {total} listed in all",
            clients.len().min(room),
            clients.len()
        ),
        t.dim,
    );
}

fn kind_label(k: NodeKind) -> &'static str {
    match k {
        NodeKind::Host => "this host",
        NodeKind::Interface => "interface",
        NodeKind::Gateway => "gateway",
        NodeKind::Neighbor => "neighbour",
        NodeKind::Cpe => "managed CPE",
        NodeKind::WiredClient => "wired client (router)",
        NodeKind::WirelessClient => "wireless client (router)",
        NodeKind::Radio => "mobile radio",
        NodeKind::Operator => "operator",
        NodeKind::Target => "probe target",
        NodeKind::Group => "group",
    }
}

fn mbps(bps: f64) -> String {
    let m = bps / 1e6;
    if m > 0.0 && m < 0.005 {
        "<0.01".into()
    } else {
        format!("{m:.2}")
    }
}

fn host(f: &mut Frame, r: Rect, a: &App) {
    let t = &a.theme;
    header(f, r, a, "");
    let Some(h) = a.net.host.as_ref() else {
        trow(
            f,
            a,
            r,
            2,
            " Host tables not read yet (they are read every few seconds on this tab)",
            t.dim,
        );
        return;
    };
    if r.width >= 120 && r.height >= 30 {
        host_wide(f, r, a, h);
        return;
    }
    // Below 90 columns the error and drop counts give way to the address,
    // which names the interface.
    let wide = r.width >= 90;
    trow(
        f,
        a,
        r,
        1,
        mcut(
            a,
            if wide {
                " IFACE        TYPE      STATE    MTU    RX Mbps   TX Mbps   ERR   DROP   ADDRESS"
            } else {
                " IFACE        TYPE      STATE    MTU    RX Mbps   TX Mbps   ADDRESS"
            },
            r.width.into(),
        ),
        t.accent,
    );
    let order = iface_order(h);
    let sel = a.net.topo.iface.min(order.len().saturating_sub(1));
    let list_h = (h.interfaces.len() as u16).min(r.height.saturating_sub(8).max(3));
    let start = sel.saturating_sub(usize::from(list_h).saturating_sub(1));
    for (k, i) in order.iter().enumerate().skip(start).take(list_h.into()) {
        let last = a
            .net
            .if_rates
            .get(&i.name)
            .and_then(|q| q.back())
            .map(|x| x.1);
        let (rx, tx) = match last {
            Some(Rate::Bps { rx, tx }) => (mbps(rx), mbps(tx)),
            Some(Rate::Reset) => ("reset".into(), "reset".into()),
            _ => ("-".into(), "-".into()),
        };
        let c = i.counters;
        let addr =
            i.v4.first()
                .map(|x| x.to_string())
                .or_else(|| i.v6.first().map(|x| x.to_string()))
                .unwrap_or_else(|| "-".into());
        let counts = if wide {
            format!(
                "  {:>4}  {:>5} ",
                c.map_or("-".into(), |c| (c.rx_errors + c.tx_errors).to_string()),
                c.map_or("-".into(), |c| (c.rx_drops + c.tx_drops).to_string()),
            )
        } else {
            String::new()
        };
        let text = format!(
            " {:<12} {:<9} {:<8} {:>5}  {:>8}  {:>8}{counts}  {addr}",
            mcut(a, &i.name, 12),
            i.kind.label(),
            mcut(a, i.state.as_deref().unwrap_or("unknown"), 8),
            i.mtu.map_or("-".into(), |m| m.to_string()),
            rx,
            tx,
        );
        let mut style = Style::default().fg(t.fg);
        if k == sel {
            style = style.add_modifier(Modifier::REVERSED);
        }
        f.buffer_mut().set_stringn(
            r.x,
            r.y + 2 + (k - start) as u16,
            &text,
            r.width.into(),
            style,
        );
    }
    if h.interfaces.len() > usize::from(list_h) {
        trow(
            f,
            a,
            r,
            2 + list_h,
            format!(
                " interfaces {}-{} of {}",
                start + 1,
                start + usize::from(list_h),
                h.interfaces.len()
            ),
            t.dim,
        );
    }
    let Some(i) = order.get(sel).copied() else {
        return;
    };
    let y0 = 3 + list_h;
    let routes: Vec<String> = h
        .routes4
        .iter()
        .filter(|x| x.iface == i.name && x.up)
        .map(|x| match x.gateway {
            Some(g) => format!("default via {g} m{}", x.metric),
            None => format!("{}/{} on-link", x.dest, x.prefix()),
        })
        .collect();
    let detail = [
        format!(
            " {}  {}  index {}  {}",
            i.name,
            i.kind.label(),
            i.index.map_or("-".into(), |x| x.to_string()),
            i.master.as_ref().map_or(String::new(), |m| format!("port of {m}"))
        ),
        format!(
            " IPv4 {}   IPv6 {}",
            if i.v4.is_empty() {
                "none read".into()
            } else {
                i.v4.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(" ")
            },
            if i.v6.is_empty() {
                "none (link-local not shown)".into()
            } else {
                i.v6.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(" ")
            }
        ),
        format!(
            " Routes {}",
            if routes.is_empty() {
                "none".into()
            } else {
                routes.join("  ")
            }
        ),
        match i.counters {
            Some(c) => format!(
                " Total RX {} B / {} pkt   TX {} B / {} pkt   (cumulative since the interface came up)",
                c.rx_bytes, c.rx_packets, c.tx_bytes, c.tx_packets
            ),
            None => " Counters unavailable".into(),
        },
    ];
    for (k, l) in detail.iter().enumerate() {
        if y0 + (k as u16) < r.height {
            trow(
                f,
                a,
                r,
                y0 + k as u16,
                mcut(a, l, r.width.into()),
                if k == 0 { t.value } else { t.dim },
            );
        }
    }
    let ch_top = y0 + detail.len() as u16;
    let room = r.height.saturating_sub(ch_top + 1);
    if room < 4 {
        return;
    }
    let q = a.net.if_rates.get(&i.name);
    let pts = |rx: bool| -> Vec<Vec<(u64, f64)>> {
        let mut segs: Vec<Vec<(u64, f64)>> = vec![vec![]];
        for &(at, rate) in q.into_iter().flatten() {
            match rate {
                Rate::Bps { rx: a, tx: b } => segs
                    .last_mut()
                    .unwrap()
                    .push((at, if rx { a } else { b } / 1e6)),
                _ => segs.push(vec![]),
            }
        }
        segs.retain(|s| !s.is_empty());
        segs
    };
    let now = h.at_ms;
    let half = room / 2;
    for (k, (name, rx)) in [("RX", true), ("TX", false)].into_iter().enumerate() {
        let segs = pts(rx);
        let peak = segs.iter().flatten().map(|p| p.1).fold(0., f64::max);
        let top = plot::ceiling(peak).max(0.01);
        let area = Rect::new(
            r.x + 10,
            r.y + ch_top + k as u16 * half + 1,
            r.width.saturating_sub(12),
            half.saturating_sub(1),
        );
        trow(
            f,
            a,
            r,
            ch_top + k as u16 * half,
            format!(
                " {name} Mbps  top {top}   last {} min, bars per {} s",
                IF_SPAN_MS / 60_000,
                IF_SPAN_MS / 1000 / area.width.div_ceil(2).max(1) as u64
            ),
            t.dim,
        );
        if segs.is_empty() {
            trow(
                f,
                a,
                area,
                area.height / 2,
                "No rate yet: two reads are needed",
                t.dim,
            );
            continue;
        }
        let spec = Plot {
            w: area.width.into(),
            h: area.height.into(),
            lo: 0.,
            hi: top,
            t0: now.saturating_sub(IF_SPAN_MS),
            t1: now,
            cursor: None,
            ticks: plot::ticks(top, area.height.into()),
            times: Vec::new(),
            glyphs: glyphs_of(a),
        };
        plot::bars(&spec, &segs).paint(f.buffer_mut(), area, |role| {
            palette(t, role, if rx { t.ok } else { t.value })
        });
    }
}

/// The order the host page lists interfaces in: those with a default route
/// first, loopback last.
fn iface_order(h: &HostFacts) -> Vec<&crate::network::host::Interface> {
    let mut order: Vec<&crate::network::host::Interface> = h.interfaces.iter().collect();
    order.sort_by_key(|i| {
        (
            !h.routes4
                .iter()
                .any(|r| r.iface == i.name && r.is_default()),
            i.kind == crate::network::host::IfKind::Loopback,
            i.name.clone(),
        )
    });
    order
}

/// One direction of an interface's rate over `IF_SPAN_MS`, in a panel.
fn if_chart(f: &mut Frame, area: Rect, a: &App, h: &HostFacts, name: &str, rx: bool) {
    let t = &a.theme;
    let q = a.net.if_rates.get(name);
    let mut segs: Vec<Vec<(u64, f64)>> = vec![vec![]];
    for &(at, rate) in q.into_iter().flatten() {
        match rate {
            Rate::Bps { rx: r, tx } => segs
                .last_mut()
                .unwrap()
                .push((at, if rx { r } else { tx } / 1e6)),
            _ => segs.push(vec![]),
        }
    }
    segs.retain(|s| !s.is_empty());
    let title = format!(
        "{name} {} · Mbps · {} min · sysfs counters",
        if rx { "RX" } else { "TX" },
        IF_SPAN_MS / 60_000
    );
    let block = super::tabs::panel(title, &a.theme);
    let inner = block.inner(area);
    f.render_widget(block, area);
    if inner.height < 3 || inner.width < 12 {
        return;
    }
    if segs.is_empty() {
        trow(
            f,
            a,
            inner,
            inner.height / 2,
            " No rate yet: two reads are needed",
            t.dim,
        );
        return;
    }
    let peak = segs.iter().flatten().map(|p| p.1).fold(0., f64::max);
    let top = plot::ceiling(peak).max(0.01);
    let pr = Rect::new(inner.x + 7, inner.y, inner.width - 7, inner.height - 1);
    let spec = Plot {
        w: pr.width.into(),
        h: pr.height.into(),
        lo: 0.,
        hi: top,
        t0: h.at_ms.saturating_sub(IF_SPAN_MS),
        t1: h.at_ms,
        cursor: None,
        ticks: plot::ticks(top, pr.height.into()),
        times: plot::time_guides(
            h.at_ms.saturating_sub(IF_SPAN_MS),
            h.at_ms,
            pr.width.into(),
            16,
        ),
        glyphs: glyphs_of(a),
    };
    plot::bars(&spec, &segs).paint(f.buffer_mut(), pr, |role| {
        palette(t, role, if rx { t.ok } else { t.value })
    });
    trow(
        f,
        a,
        inner,
        0,
        format!("{:>6}", super::network::mbps_label(Some(top))),
        t.dim,
    );
    trow(f, a, inner, inner.height - 2, format!("{:>6}", "0"), t.dim);
    trow(
        f,
        a,
        inner,
        inner.height - 1,
        format!(
            " Mbps  -{} min{:>w$}",
            IF_SPAN_MS / 60_000,
            "now",
            w = usize::from(pr.width).saturating_sub(8)
        ),
        t.dim,
    );
}

/// HOST B from 120 columns: the interface table across the top, the
/// selected interface's detail and RX rate on the left, routes, neighbours,
/// addresses, source selection and the TX rate on the right. Only facts this
/// host's tables hold are shown.
fn host_wide(f: &mut Frame, r: Rect, a: &App, h: &HostFacts) {
    let t = &a.theme;
    let order = iface_order(h);
    let sel = a.net.topo.iface.min(order.len().saturating_sub(1));
    let list_h = (order.len() as u16 + 4).min(r.height / 3).max(5);
    let top = Rect::new(r.x, r.y + 1, r.width, list_h);
    let block = super::tabs::decision_panel(format!("INTERFACES · {} read", order.len()), t);
    let inner = block.inner(top);
    f.render_widget(block, top);
    trow(
        f,
        a,
        inner,
        0,
        "  name         kind      state     MTU IPv4                 IPv6                       RX Mbps  TX Mbps  err  drop",
        t.dim,
    );
    let room = usize::from(inner.height.saturating_sub(2));
    let start = sel.saturating_sub(room.saturating_sub(1));
    for (k, i) in order.iter().enumerate().skip(start).take(room) {
        let (rx, tx) = match a
            .net
            .if_rates
            .get(&i.name)
            .and_then(|q| q.back())
            .map(|x| x.1)
        {
            Some(Rate::Bps { rx, tx }) => (
                super::network::mbps_label(Some(rx / 1e6)),
                super::network::mbps_label(Some(tx / 1e6)),
            ),
            Some(Rate::Reset) => ("reset".into(), "reset".into()),
            _ => ("-".into(), "-".into()),
        };
        let c = i.counters;
        let line = format!(
            " {}{:<12} {:<9} {:<8} {:>5} {:<20} {:<26} {:>7}  {:>7} {:>4} {:>5}",
            if k == sel { ">" } else { " " },
            cut(&i.name, 12),
            i.kind.label(),
            cut(i.state.as_deref().unwrap_or("unknown"), 8),
            i.mtu.map_or("-".into(), |m| m.to_string()),
            i.v4.first().map_or("none".into(), |x| x.to_string()),
            i.v6.first()
                .map_or("none".into(), |x| cut(&x.to_string(), 26)),
            rx,
            tx,
            c.map_or("-".into(), |c| (c.rx_errors + c.tx_errors).to_string()),
            c.map_or("-".into(), |c| (c.rx_drops + c.tx_drops).to_string()),
        );
        trow(
            f,
            a,
            inner,
            (k - start) as u16 + 1,
            mcut(a, &line, inner.width.into()),
            if k == sel { t.accent } else { t.fg },
        );
    }
    trow(
        f,
        a,
        inner,
        inner.height - 1,
        format!(
            " {} of {} · addresses and counters from /proc and /sys/class/net/*/statistics",
            order.len().min(room),
            order.len()
        ),
        t.dim,
    );
    let Some(i) = order.get(sel).copied() else {
        return;
    };
    let low = Rect::new(
        r.x,
        top.bottom(),
        r.width,
        r.bottom().saturating_sub(top.bottom() + 1),
    );
    // DETAIL and ROUTES AND NEIGHBOURS share the upper row, the RX and TX
    // charts the lower one: one height for both charts, so their bodies,
    // borders and time axes line up.
    let chart_h = match low.height {
        0..=11 => 0,
        12..=17 => low.height - 8,
        h => (h * 2 / 5).max(9),
    };
    let half = low.width / 2;
    let upper_h = low.height - chart_h;
    let left = Rect::new(low.x, low.y, half, upper_h);
    let right = Rect::new(low.x + half + 1, low.y, low.width - half - 1, upper_h);
    let detail_h = left.height;
    let block = super::tabs::panel(format!("DETAIL {} · {}", i.name, i.kind.label()), &a.theme);
    let d = block.inner(Rect::new(left.x, left.y, left.width, detail_h));
    f.render_widget(block, Rect::new(left.x, left.y, left.width, detail_h));
    let join = |v: Vec<String>| {
        if v.is_empty() {
            "none".to_string()
        } else {
            v.join(" ")
        }
    };
    let lines = [
        format!(" state    {}", i.state.as_deref().unwrap_or("unknown")),
        format!(" MTU      {}", i.mtu.map_or("-".into(), |m| m.to_string())),
        format!(
            " IPv4     {}",
            join(i.v4.iter().map(|x| x.to_string()).collect())
        ),
        format!(
            " IPv6     {}",
            join(i.v6.iter().map(|x| x.to_string()).collect())
        ),
        format!(" parent   {}", i.master.as_deref().unwrap_or("-")),
        match (i.counters, a.net.topo.detail) {
            (Some(c), true) => format!(
                " total    RX {} B / {} pkt · TX {} B / {} pkt",
                c.rx_bytes, c.rx_packets, c.tx_bytes, c.tx_packets
            ),
            (Some(c), false) => format!(
                " total    RX {} / {} pkt · TX {} / {} pkt · Enter exact",
                crate::ui::widgets::bytes(c.rx_bytes),
                c.rx_packets,
                crate::ui::widgets::bytes(c.tx_bytes),
                c.tx_packets
            ),
            (None, _) => " total    counters unavailable".into(),
        },
        match i.counters {
            Some(_) => "          (cumulative since the interface came up)".into(),
            None => String::new(),
        },
        format!(" source   /sys/class/net/{}", i.name),
    ];
    for (k, l) in lines.iter().enumerate().take(usize::from(d.height)) {
        trow(
            f,
            a,
            d,
            k as u16,
            mcut(a, l, d.width.into()),
            if k == 0 { t.value } else { t.fg },
        );
    }
    if chart_h > 0 {
        let y = low.y + upper_h;
        if_chart(
            f,
            Rect::new(left.x, y, left.width, chart_h),
            a,
            h,
            &i.name,
            true,
        );
        if_chart(
            f,
            Rect::new(right.x, y, right.width, chart_h),
            a,
            h,
            &i.name,
            false,
        );
    }
    let rr = right;
    let block = super::tabs::panel(
        "ROUTES AND NEIGHBOURS · /proc/net/route · ipv6_route · arp".into(),
        &a.theme,
    );
    let ri = block.inner(rr);
    f.render_widget(block, rr);
    let mut out: Vec<(String, Color)> = vec![(
        format!(
            " {:<4} {:<16} {:<24} {:<8} {:>6}",
            "fam", "dest", "via", "dev", "metric"
        ),
        t.dim,
    )];
    let d4 = h.defaults4();
    let d6 = h.defaults6();
    for x in &d4 {
        out.push((
            format!(
                " IPv4 {:<16} {:<24} {:<8} {:>6}",
                "default",
                x.gateway.map_or("-".into(), |g| g.to_string()),
                x.iface,
                x.metric
            ),
            t.fg,
        ));
    }
    for x in &d6 {
        out.push((
            format!(
                " IPv6 {:<16} {:<24} {:<8} {:>6}",
                "default",
                x.gateway.map_or("-".into(), |g| cut(&g.to_string(), 24)),
                x.iface,
                x.metric
            ),
            t.fg,
        ));
    }
    if d4.is_empty() && d6.is_empty() {
        out.push((" no default route read".into(), t.warn));
    }
    for x in h
        .routes4
        .iter()
        .filter(|x| x.up && !x.is_default() && x.iface == i.name)
    {
        out.push((
            format!(
                " IPv4 {:<16} {:<24} {:<8} {:>6}",
                format!("{}/{}", x.dest, x.prefix()),
                x.gateway.map_or("on-link".into(), |g| g.to_string()),
                x.iface,
                x.metric
            ),
            t.dim,
        ));
    }
    let mut pick: Vec<(String, Color)> = Vec::new();
    pick.push((String::new(), t.fg));
    pick.push((" SOURCE SELECTION".into(), t.accent));
    let target = a.net.key().map(|k| k.target.host.clone());
    match target
        .as_deref()
        .and_then(|s| s.parse::<std::net::Ipv4Addr>().ok())
    {
        Some(ip) => match h.route_to(ip) {
            Some(rt) => {
                let src = h
                    .interface(&rt.iface)
                    .and_then(|x| x.v4.first())
                    .map_or("no IPv4 address".into(), |x| x.to_string());
                pick.push((
                    format!("   to {ip} the route picks {src} on {}", rt.iface),
                    t.fg,
                ));
                pick.push((
                    "   method: longest prefix over /proc/net/route, no packet sent".into(),
                    t.dim,
                ));
            }
            None => pick.push((format!("   no IPv4 route to {ip}"), t.warn)),
        },
        None => pick.push((
            match target {
                Some(n) => format!("   {n} is a name: its route is not resolved here"),
                None => "   no target selected (u on Latency adds one)".into(),
            },
            t.dim,
        )),
    }
    let neigh: Vec<&crate::network::host::Neighbor> = h.neighbors.iter().collect();
    out.push((String::new(), t.fg));
    out.push((
        format!(" NEIGHBOURS ({}) · IPv4 from /proc/net/arp", neigh.len()),
        t.accent,
    ));
    // The source selection always fits; the neighbour list takes what is
    // left, up to six (the heading carries the full count). On a short
    // panel the method note and the spacer give their rows to a neighbour.
    let rows = usize::from(ri.height);
    if !neigh.is_empty() && out.len() + pick.len() >= rows {
        pick.retain(|(l, _)| !l.is_empty() && !l.starts_with("   method:"));
    }
    let left = rows.saturating_sub(out.len() + pick.len());
    let show = neigh.len().min(6).min(left);
    for nb in neigh.iter().take(show) {
        out.push((
            format!(
                "   {:<18} dev {:<8} {}",
                nb.ip,
                nb.iface,
                match nb.state {
                    crate::network::host::NeighState::Resolved => "resolved once",
                    crate::network::host::NeighState::Incomplete => "no answer recorded",
                }
            ),
            t.fg,
        ));
    }
    if neigh.len() > show && out.len() + 1 + pick.len() <= rows {
        out.push((format!("   {show} of {} shown", neigh.len()), t.dim));
    }
    out.extend(pick);
    for (k, (l, c)) in out.iter().enumerate().take(usize::from(ri.height)) {
        trow(f, a, ri, k as u16, mcut(a, l, ri.width.into()), *c);
    }
}
/// The window of the interface rate bars.
const IF_SPAN_MS: u64 = 10 * 60_000;

/// One segment of the path view: from, to, how it is known and what.
pub struct Segment {
    pub from: String,
    pub to: String,
    pub evidence: Evidence,
    pub known: String,
}

/// The trace state of the path view for the selected target, as one word
/// and the lines that say it.
fn trace_state(a: &App, target: &str) -> (&'static str, String) {
    let n = &a.net;
    if let Some(h) = &n.topo.tracing {
        return (
            "running",
            format!("Hop listing: tracepath to {h} running (bounded 30 s) · x cancel"),
        );
    }
    match &n.topo.trace {
        Some((h, Ok(hops))) if h == target => {
            let reached = hops.iter().any(|x| x.addr.as_deref() == Some(target));
            if reached {
                (
                    "completed",
                    format!(
                        "Hop listing: completed, {} hops, target reached",
                        hops.len()
                    ),
                )
            } else {
                (
                    "partial",
                    format!(
                        "Hop listing: partial, {} hops, the target did not answer",
                        hops.len()
                    ),
                )
            }
        }
        Some((h, Err(e))) if h == target => match e.as_str() {
            "Cancelled" => ("cancelled", "Hop listing: cancelled, nothing kept".into()),
            "tracepath is not installed" => (
                "tool unavailable",
                "Hop listing: tracepath is not installed (optional, iputils)".into(),
            ),
            e if e.starts_with("Timed out") => ("timed out", format!("Hop listing: {e}")),
            e => ("failed", format!("Hop listing: {e}")),
        },
        _ if n.replay.is_some() || n.preview => (
            "replay unavailable",
            "Hop listing: not available in a replay or preview, nothing is run".into(),
        ),
        _ => (
            "ready",
            "Hop listing: not run · g runs tracepath once".into(),
        ),
    }
}

/// The ordered logical relationships from this host to the selected target.
/// Each link is labelled with how it is known; the router is never assumed
/// to be the gateway.
pub fn path_segments(a: &App) -> Vec<Segment> {
    let n = &a.net;
    let Some(k) = n.key() else {
        return Vec::new();
    };
    let target = k.target.host.clone();
    let rf = router_facts(a);
    let h: Option<&HostFacts> = n.host.as_ref();
    let ip: Option<std::net::Ipv4Addr> = target.parse().ok();
    let route = h.zip(ip).and_then(|(h, ip)| h.route_to(ip));
    let iface = route.and_then(|x| h.and_then(|h| h.interface(&x.iface)));
    let src = iface.and_then(|i| i.v4.first()).map(|x| x.to_string());
    let mut nodes: Vec<(String, Evidence, String)> =
        vec![("this host".into(), Evidence::Observed, String::new())];
    nodes.push(match (route, iface) {
        (Some(x), Some(i)) => (
            i.name.clone(),
            Evidence::Observed,
            format!(
                "interface {} · source {} · route {}/{} m{}",
                i.state.as_deref().unwrap_or("?"),
                src.clone().unwrap_or_else(|| "not read".into()),
                x.dest,
                x.prefix(),
                x.metric
            ),
        ),
        _ if h.is_none() => (
            "interface".into(),
            Evidence::Unavailable,
            "host tables not read".into(),
        ),
        _ if ip.is_none() => (
            "interface".into(),
            Evidence::Unavailable,
            "the target is a name: its route is not resolved here".into(),
        ),
        _ => (
            "interface".into(),
            Evidence::Unavailable,
            "no route to the target".into(),
        ),
    });
    let gw = route.and_then(|x| x.gateway);
    if let Some(g) = gw {
        nodes.push((
            format!("gateway {g}"),
            Evidence::Observed,
            "next hop of the route".into(),
        ));
    } else if route.is_some() {
        nodes.push((
            "on-link".into(),
            Evidence::Observed,
            "the target is on-link: no gateway".into(),
        ));
    }
    if let Some(rf) = &rf {
        let same = gw.map(std::net::IpAddr::V4) == rf.addr && rf.addr.is_some();
        nodes.push((
            "managed router".into(),
            if same {
                Evidence::Logical
            } else {
                Evidence::Unverified
            },
            if same {
                "same address as the gateway".into()
            } else {
                "unverified: not the gateway's address, something may sit between".into()
            },
        ));
        if let Some(r) = &rf.radio {
            nodes.push((
                format!("radio {}", r.split("  ").next().unwrap_or(r)),
                if rf.stale {
                    Evidence::Stale
                } else {
                    Evidence::RouterReported
                },
                r.clone(),
            ));
        }
        if let Some(o) = &rf.operator {
            nodes.push((
                format!("operator {o}"),
                Evidence::Logical,
                "logical layering (not a measured link)".into(),
            ));
        }
    }
    let reached = matches!(&n.topo.trace, Some((hst, Ok(hops))) if *hst == target
        && hops.iter().any(|x| x.addr.as_deref() == Some(target.as_str())));
    nodes.push((
        target.clone(),
        if reached {
            Evidence::Measured
        } else {
            Evidence::Unavailable
        },
        if reached {
            "tracepath reached it".into()
        } else {
            "links before the target were not observed".into()
        },
    ));
    nodes
        .windows(2)
        .map(|w| Segment {
            from: w[0].0.clone(),
            to: w[1].0.clone(),
            evidence: w[1].1,
            known: w[1].2.clone(),
        })
        .collect()
}

/// `ICMP P50 28.8 ms · max 126 ms · 57/60 replies (run #4)` for the selected
/// target, from the engine's statistics.
fn end_to_end(a: &App) -> String {
    let n = &a.net;
    let s = n.stats();
    if s.attempts == 0 {
        return "end to end: not measured yet (Enter on Latency runs it)".into();
    }
    format!(
        "end to end: {} P50 {} ms · max {} ms · {}/{} replies",
        n.key().map_or("", |k| match k.kind {
            crate::network::ProbeKind::Icmp => "ICMP",
            crate::network::ProbeKind::Tcp => "TCP",
        }),
        super::network::value(s.p50_ms),
        super::network::value(s.max_ms),
        s.replies,
        s.attempts
    )
}

/// SEGMENT n EVIDENCE: the selected segment, what it claims and what it does
/// not.
fn segment_evidence(f: &mut Frame, area: Rect, a: &App, segs: &[Segment], sel: usize) {
    let t = &a.theme;
    let Some(s) = segs.get(sel) else { return };
    let block = super::tabs::panel(
        format!("SEGMENT {} EVIDENCE · {}", sel + 1, s.evidence.label()),
        &a.theme,
    );
    let inner = block.inner(area);
    f.render_widget(block, area);
    let mut lines = vec![
        (format!(" from      {}", s.from), t.fg),
        (format!(" to        {}", s.to), t.fg),
        (
            format!(" evidence  {}", s.evidence.label()),
            ev_color(a, s.evidence),
        ),
        (format!(" known     {}", s.known), t.fg),
        (
            " not claimed  a physical link, its health, who operates it".into(),
            t.dim,
        ),
        (String::new(), t.fg),
    ];
    if let Some((_, Ok(hops))) = &a.net.topo.trace {
        lines.push((" HOPS (tracepath, first answer per TTL)".into(), t.accent));
        for hop in hops {
            lines.push((
                format!(
                    "  {:>2}  {:<22} {}",
                    hop.ttl,
                    hop.addr.as_deref().unwrap_or("no reply"),
                    hop.rtt_ms.map_or(String::new(), |v| format!("{v:.1} ms"))
                ),
                if hop.addr.is_some() { t.fg } else { t.warn },
            ));
        }
    } else {
        lines.push((" OTHER DESTINATIONS".into(), t.accent));
        if a.net.streams().len() < 2 {
            lines.push((" none: one target is measured".into(), t.dim));
        }
        let cur = a.net.key().cloned();
        for (k, rows, _) in a.net.streams() {
            if Some(k) == cur.as_ref() {
                continue;
            }
            let ok = rows
                .iter()
                .filter(|r| r.outcome == crate::network::ProbeOutcome::Success)
                .count();
            // One host can answer ICMP and refuse a TCP port: every entry
            // names its protocol and port.
            let proto = match (k.kind, k.target.port) {
                (crate::network::ProbeKind::Tcp, Some(p)) => format!("tcp/{p}"),
                (crate::network::ProbeKind::Tcp, None) => "tcp".into(),
                (crate::network::ProbeKind::Icmp, _) => "icmp".into(),
            };
            lines.push((format!(" {} · {proto}", k.target.host), t.fg));
            lines.push((
                format!("   {ok}/{} replies in the window", rows.len()),
                t.dim,
            ));
        }
    }
    // Long lines wrap under their label instead of being cut.
    let width = usize::from(inner.width).max(12);
    let mut wrapped: Vec<(String, Color)> = Vec::new();
    for (l, c) in lines {
        if l.chars().count() <= width {
            wrapped.push((l, c));
            continue;
        }
        let indent = l.len() - l.trim_start().len()
            + l.trim_start().find("  ").map_or(0, |p| {
                p + l.trim_start()[p..].len() - l.trim_start()[p..].trim_start().len()
            });
        let indent = indent.min(width / 2);
        let mut cur = String::new();
        for word in l.split(' ') {
            if !cur.is_empty() && cur.chars().count() + 1 + word.chars().count() > width {
                wrapped.push((cur, c));
                cur = " ".repeat(indent);
            }
            if !cur.is_empty() && !cur.ends_with(' ') {
                cur.push(' ');
            }
            cur.push_str(word);
        }
        wrapped.push((cur, c));
    }
    let lines = wrapped;
    let room = usize::from(inner.height);
    let total = lines.len();
    for (k, (l, c)) in lines.into_iter().take(room).enumerate() {
        trow(f, a, inner, k as u16, mcut(a, &l, inner.width.into()), c);
    }
    if total > room && room > 0 {
        trow(
            f,
            a,
            inner,
            inner.height - 1,
            format!(" {} more lines not shown", total - room + 1),
            t.warn,
        );
    }
}

fn path(f: &mut Frame, r: Rect, a: &App) {
    let t = &a.theme;
    header(f, r, a, "");
    let n = &a.net;
    let Some(k) = n.key() else {
        trow(f, a, r, 2, " Select a target on Latency first (u)", t.dim);
        return;
    };
    let target = k.target.host.clone();
    let segs = path_segments(a);
    let sel = n.topo.segment.min(segs.len().saturating_sub(1));
    let (state, trace_line) = trace_state(a, &target);
    let wide = r.width >= 120;
    let box_h = if r.width >= 140 && r.height >= 34 {
        (segs.len() as u16 + 13).min(r.height / 2)
    } else {
        r.height.saturating_sub(1)
    };
    let top = Rect::new(r.x, r.y + 1, r.width, box_h);
    let block = super::tabs::decision_panel(
        format!("PATH · {target} · ordered logical relationships · hop listing {state}"),
        t,
    );
    let inner = block.inner(top);
    f.render_widget(block, top);
    let mut y = 0u16;
    if wide && inner.height >= 12 {
        // The chain across: names, a stroke by evidence, the evidence tag.
        let cell = (usize::from(inner.width) / (segs.len() + 1)).clamp(10, 24);
        let mut names = String::new();
        let mut line = String::new();
        let mut tags = String::new();
        let ascii = a.graph.is_ascii();
        let first = segs
            .first()
            .map_or("this host".to_string(), |s| s.from.clone());
        names.push_str(&format!(" {:<cell$}", cut(&first, cell - 1)));
        line.push_str(&" ".repeat(cell + 1));
        tags.push_str(&" ".repeat(cell + 1));
        for s in &segs {
            names.push_str(&format!("{:<cell$}", cut(&s.to, cell - 1)));
            let (hz, _) = strokes(s.evidence, ascii);
            line.push_str(&format!("{} ", hz.to_string().repeat(cell - 1)));
            tags.push_str(&format!(
                "{:<cell$}",
                format!("{} {}", tag(s.evidence), cut(s.evidence.label(), cell - 5))
            ));
        }
        trow(f, a, inner, 1, mcut(a, &names, inner.width.into()), t.fg);
        trow(f, a, inner, 2, mcut(a, &line, inner.width.into()), t.dim);
        trow(f, a, inner, 3, mcut(a, &tags, inner.width.into()), t.dim);
        y = 5;
    }
    trow(
        f,
        a,
        inner,
        y,
        if wide {
            "  #      from               to                     evidence         what is known"
        } else {
            "  #      to                     what is known"
        },
        t.dim,
    );
    y += 1;
    for (i, s) in segs.iter().enumerate() {
        if y + 3 >= inner.height {
            break;
        }
        let l = if wide {
            format!(
                " {}{}  {} {:<18} {:<22} {:<16} {}",
                if i == sel { ">" } else { " " },
                i + 1,
                tag(s.evidence),
                cut(&s.from, 18),
                cut(&s.to, 22),
                s.evidence.label(),
                s.known
            )
        } else {
            format!(
                " {}{}  {} {:<22} {}",
                if i == sel { ">" } else { " " },
                i + 1,
                tag(s.evidence),
                cut(&s.to, 22),
                s.known
            )
        };
        trow(
            f,
            a,
            inner,
            y,
            mcut(a, &l, inner.width.into()),
            if i == sel {
                t.accent
            } else {
                ev_color(a, s.evidence)
            },
        );
        y += 1;
    }
    y += 1;
    trow(
        f,
        a,
        inner,
        y.min(inner.height - 3),
        mcut(a, &format!(" {}", end_to_end(a)), inner.width.into()),
        t.value,
    );
    trow(
        f,
        a,
        inner,
        inner.height - 2,
        mcut(a, &format!(" {trace_line}"), inner.width.into()),
        match state {
            "failed" | "timed out" | "tool unavailable" => t.danger,
            "running" | "partial" | "cancelled" => t.warn,
            _ => t.dim,
        },
    );
    trow(
        f,
        a,
        inner,
        inner.height - 1,
        " unknown sections stay unknown: the router is not assumed to be the gateway",
        t.dim,
    );
    let low = Rect::new(
        r.x,
        top.bottom(),
        r.width,
        r.bottom().saturating_sub(top.bottom()),
    );
    if low.height < 8 {
        return;
    }
    let left_w = if r.width >= 160 { 52 } else { low.width / 3 };
    segment_evidence(
        f,
        Rect::new(low.x, low.y, left_w, low.height),
        a,
        &segs,
        sel,
    );
    let right = Rect::new(
        low.x + left_w + 1,
        low.y,
        low.width - left_w - 1,
        low.height,
    );
    let block = super::tabs::panel(
        format!("END TO END · {target} · ms · same data as Latency"),
        &a.theme,
    );
    let ci = block.inner(right);
    f.render_widget(block, right);
    let segs = super::network::series(n);
    super::network::rtt_chart(f, ci, a, &super::network::RttInput::selected(n, &segs));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::network::host::{parse_arp, parse_dev, parse_route4, IfKind, Interface};

    pub(crate) fn host_facts(at: u64, bytes: u64) -> HostFacts {
        let mut h = HostFacts {
            at_ms: at,
            routes4: parse_route4(crate::network::host::tests::ROUTE),
            neighbors: parse_arp(crate::network::host::tests::ARP),
            ..Default::default()
        };
        for (name, mut c) in parse_dev(crate::network::host::tests::DEV) {
            c.rx_bytes += bytes;
            c.tx_bytes += bytes / 4;
            h.interfaces.push(Interface {
                kind: match name.as_str() {
                    "lo" => IfKind::Loopback,
                    "wlan0" => IfKind::Wireless,
                    _ => IfKind::Ethernet,
                },
                v4: if name == "eth0" {
                    vec!["10.0.2.15".parse().unwrap()]
                } else {
                    vec![]
                },
                name,
                index: Some(2),
                state: Some("up".into()),
                mtu: Some(1500),
                counters: Some(c),
                v6: vec![],
                master: None,
            });
        }
        h
    }

    pub(crate) fn topo_app(devices: usize) -> App {
        let mut a = App::new(
            crate::theme::by_name("dark"),
            crate::theme::GraphStyle::Braille,
            crate::app::View::Full,
            100,
            2000,
        );
        let mut s = crate::model::Snapshot {
            router: "192.168.8.1".into(),
            ..Default::default()
        };
        s.device.name = Some("Test CPE".into());
        s.connection.net_type = "LTE".into();
        s.plmn.name = "Test Net".into();
        s.clients = (0..devices)
            .map(|i| crate::model::Client {
                name: Some(format!("device-{i:03}")),
                ip: Some(format!("192.168.8.{}", 20 + i)),
                ..Default::default()
            })
            .collect();
        s.wired_hosts = Some(vec![]);
        a.snap = Some(s);
        a.net.preview = true;
        for k in 0..6 {
            a.net
                .set_host(host_facts(1_000_000 + k * 5000, k * 625_000));
        }
        a.net.target("192.0.2.10").unwrap();
        a
    }

    pub(crate) fn text(a: &App, w: u16, h: u16) -> String {
        let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(w, h)).unwrap();
        let frame = t.draw(|f| draw(f, f.area(), a)).unwrap();
        (0..h)
            .map(|y| {
                (0..w)
                    .map(|x| frame.buffer[(x, y)].symbol().to_string())
                    .collect::<String>()
                    + "\n"
            })
            .collect()
    }

    #[test]
    fn the_map_never_hides_a_device_without_a_count() {
        for n in [1, 5, 15, 30, 60, 100] {
            for (w, h) in [(80, 24), (120, 34), (200, 55)] {
                let a = topo_app(n);
                let s = text(&a, w, h);
                let topo = model(&a);
                let rows = map_rows(&a, &topo);
                if w >= 120 {
                    // The layered map keeps clients in their group box, with
                    // the count, and the inventory lists them.
                    assert!(s.contains(&format!("CLIENTS {n}")), "{n} at {w}x{h}\n{s}");
                    continue;
                }
                let fits = rows.len() <= a.net.topo.room.get();
                assert!(
                    fits || s.contains(&format!("of {}", rows.len())),
                    "{n} devices at {w}x{h} lost rows silently\n{s}"
                );
                assert!(s.contains("Wireless clients"), "{n} {w}x{h}\n{s}");
                let g = topo.find("grp:wireless").unwrap();
                let r = rows.iter().find(|r| r.node == g).unwrap();
                match r.hidden {
                    Some((_, total)) => assert_eq!(total, n),
                    None => assert_eq!(topo.children(g).count(), n),
                }
            }
        }
    }

    #[test]
    fn the_owner_choice_survives_a_refresh_and_selection_moves() {
        let mut a = topo_app(30);
        a.net.page = 3;
        let sel = |a: &mut App, id: &str| {
            for _ in 0..200 {
                if a.net.topo.selected.as_deref() == Some(id) {
                    return;
                }
                topo_key(a, KeyCode::Down);
            }
            panic!("{id} not reachable")
        };
        let _ = text(&a, 80, 24);
        sel(&mut a, "grp:wireless");
        let before = map_rows(&a, &model(&a)).len();
        topo_key(&mut a, KeyCode::Char(' '));
        let after = map_rows(&a, &model(&a)).len();
        assert_ne!(before, after, "space toggles the group");
        a.net.set_host(host_facts(2_000_000, 9_000_000));
        assert_eq!(map_rows(&a, &model(&a)).len(), after, "a refresh keeps it");
        topo_key(&mut a, KeyCode::Backspace);
        assert_eq!(a.net.topo.selected.as_deref(), Some("cpe"));
        topo_key(&mut a, KeyCode::Char('b'));
        assert!(a.net.topo.legend);
        assert!(text(&a, 100, 30).contains("EVIDENCE"));
        topo_key(&mut a, KeyCode::Char('b'));
        topo_key(&mut a, KeyCode::Char('z'));
        assert_eq!(a.net.topo.view, TopoView::Host);
        topo_key(&mut a, KeyCode::Char('z'));
        assert_eq!(a.net.topo.view, TopoView::Path);
        // Preview never runs a path measurement.
        topo_key(&mut a, KeyCode::Char('g'));
        assert!(a.net.topo.tracing.is_none());
        assert!(matches!(&a.net.topo.trace, Some((_, Err(_)))));
    }

    #[test]
    fn host_and_path_say_what_is_known() {
        let mut a = topo_app(3);
        a.net.topo.view = TopoView::Host;
        let s = text(&a, 120, 34);
        assert!(s.contains("eth0") && s.contains("10.0.2.15"), "{s}");
        // Rates go through the one Mbps formatter of the Network tab.
        assert!(s.contains("1.0 "), "1 Mbit/s of 5 s deltas: {s}");
        assert!(s.contains("cumulative"), "{s}");
        a.net.topo.view = TopoView::Path;
        let s = text(&a, 120, 34);
        assert!(s.contains("gateway 10.0.2.1"), "gateway {s}");
        assert!(s.contains("unverified: not the gateway's address"), "{s}");
        assert!(s.contains("[?]"), "{s}");
        assert!(
            s.contains("Hop listing: not available in a replay or preview"),
            "{s}"
        );
        a.net.topo.trace = Some((
            "192.0.2.10".into(),
            Ok(crate::network::host::parse_tracepath(
                " 1:  10.0.2.1  0.5ms\n 2:  no reply\n",
            )),
        ));
        let s = text(&a, 160, 45);
        assert!(
            s.contains("no reply") && s.contains("partial, 2 hops, the target did not answer"),
            "{s}"
        );
    }

    #[test]
    fn a_counter_reset_shows_reset_not_a_spike() {
        let mut a = topo_app(1);
        a.net.set_host(host_facts(1_100_000, 0));
        a.net.topo.view = TopoView::Host;
        let s = text(&a, 120, 34);
        assert!(s.contains("reset"), "{s}");
    }

    /// The MAP and HOST keys move what the footer says they move.
    #[test]
    fn map_and_host_keys_move_the_selection() {
        use crate::network::view::TopoView;
        let mut a = rich_app();
        a.net.page = 3;
        a.net.topo.view = TopoView::Map;
        let press = |a: &mut crate::app::App, c: KeyCode| {
            assert!(topo_key(a, c), "{c:?} is handled");
        };
        let start = a.net.topo.selected.clone();
        press(&mut a, KeyCode::Char('>'));
        let next = a.net.topo.selected.clone();
        assert_ne!(start, next, "> moves to another layer");
        press(&mut a, KeyCode::Char('<'));
        assert_ne!(a.net.topo.selected, next, "< moves back");
        let before = a.net.topo.selected.clone();
        press(&mut a, KeyCode::Down);
        assert_ne!(a.net.topo.selected, before, "Down moves the node");
        press(&mut a, KeyCode::Enter);
        assert!(a.net.topo.detail, "Enter opens the inspector");
        let f = crate::ui::render_to_string(&a, 160, 45);
        assert!(f.contains("INSPECTOR"), "{f}");
        a.net.topo.view = TopoView::Host;
        let iface = a.net.topo.iface;
        press(&mut a, KeyCode::Down);
        assert_ne!(a.net.topo.iface, iface, "Down picks another interface");
        press(&mut a, KeyCode::Char('r'));
        assert!(a.net.topo.reread, "r asks for a host re-read");
        a.net.topo.view = TopoView::Path;
        a.net.topo.tracing = None;
        press(&mut a, KeyCode::Char('x'));
        assert!(a.notice.as_ref().is_some_and(|n| n.0.contains("no trace")));
    }

    /// MAP A at 200x50: boxes take the width the layers leave (wider than
    /// the 22 columns of a compact box), the selected box is drawn in the
    /// accent colour, and the selected chain's boxes in the value colour.
    #[test]
    fn map_a_wide_boxes_and_selected_chain() {
        let mut a = rich_app();
        a.net.page = 3;
        a.net.topo.view = crate::network::view::TopoView::Map;
        // Two layers down, so the chain has more than the selected box.
        assert!(topo_key(&mut a, KeyCode::Char('>')));
        assert!(topo_key(&mut a, KeyCode::Char('>')));
        let backend = ratatui::backend::TestBackend::new(200, 50);
        let mut term = ratatui::Terminal::new(backend).unwrap();
        term.draw(|f| crate::ui::draw(f, &a)).unwrap();
        let buf = term.backend().buffer().clone();
        let (accent, value) = (a.theme.accent, a.theme.value);
        // The selected box: its top edge starts at a corner with `>` next.
        let mut sel = None;
        for y in 0..50u16 {
            for x in 0..199u16 {
                if buf[(x, y)].symbol() == "┏" && buf[(x + 1, y)].symbol() == ">" {
                    sel = Some((x, y));
                }
            }
        }
        let (x0, y0) = sel.expect("a selected box");
        let mut x1 = x0 + 1;
        while x1 < 199 && buf[(x1, y0)].symbol() != "┓" {
            x1 += 1;
        }
        assert!(x1 - x0 + 1 > 22, "box width {}", x1 - x0 + 1);
        assert_eq!(
            buf[(x0, y0)].fg,
            accent,
            "the selected box is in the accent"
        );
        // At least one other box on the chain to it is in the value colour.
        let chain = (0..50u16)
            .any(|y| (0..200u16).any(|x| buf[(x, y)].symbol() == "┌" && buf[(x, y)].fg == value));
        assert!(chain, "the selected chain is marked");
    }

    /// Latency C: the selected sample's line wraps in a narrow inspector,
    /// so its RTT and outcome stay on screen.
    #[test]
    fn latency_inspector_wraps_the_selected_sample() {
        let mut a = rich_app();
        a.net.page = 1;
        a.net.pin_near(1_800_000_150_000);
        let mut seen = 0usize;
        for (w, h) in [(120, 34), (160, 45), (200, 55)] {
            let f = crate::ui::render_to_string(&a, w, h);
            if !f.contains("INSPECTOR") {
                continue;
            }
            seen += 1;
            let sel: Vec<&str> = f
                .lines()
                .skip_while(|l| !l.contains(" Selected"))
                .take(3)
                .collect();
            let text = sel.join(" ");
            assert!(text.contains("140"), "{w}x{h}: the RTT stays\n{f}");
            assert!(!text.contains('…') || text.contains("ms"), "{w}x{h}\n{f}");
        }
        assert!(seen > 0, "a size renders the inspector");
    }

    /// Correlation B: with no event in the window, the list says what the
    /// window holds and names the nearest event outside it as outside.
    #[test]
    fn correlation_names_the_nearest_event_outside() {
        use crate::network::ProbeOutcome::*;
        let mut a = base_app();
        a.net.target("192.0.2.10").unwrap();
        for i in 1..=6u32 {
            let s = sample(&a, 1, i, 1_000_000 + u64::from(i) * 1000, NoReply, None);
            a.net.ingest(s);
        }
        for i in 7..=600u32 {
            let s = sample(
                &a,
                1,
                i,
                1_000_000 + u64::from(i) * 1000,
                Success,
                Some(20.0),
            );
            a.net.ingest(s);
        }
        recorded(&mut a, 1_601_000);
        a.net.page = 4;
        let f = crate::ui::render_to_string(&a, 160, 45);
        assert!(f.contains("this window:"), "{f}");
        assert!(f.contains("nearest outside the window: "), "{f}");
    }

    /// The five lab-frames findings, each on its rendered frame.
    #[test]
    fn lab_findings_hold() {
        use crate::network::view::TopoView;
        let ws = workspaces(rich_app());
        let get = |name: &str| ws.iter().find(|(n, _)| *n == name).map(|(_, a)| a).unwrap();
        // L1: at 80 columns the Latency target line keeps the target and
        // its reply count, or says it was cut.
        let f = crate::ui::render_to_string(get("latency"), 80, 24);
        let line = f.lines().find(|l| l.contains(" TARGET ")).unwrap();
        assert!(line.contains("192.0.2.10"), "{line}");
        assert!(line.contains("n=") || line.contains("LAST RUN"), "{line}");
        // L2: a cut Diagnostics inspector line ends in an ellipsis.
        for (w, h) in [(80, 24), (100, 30)] {
            let f = crate::ui::render_to_string(get("diagnostics"), w, h);
            let line = f.lines().find(|l| l.contains(" attempts ")).unwrap();
            assert!(
                line.contains("local errors") || line.contains('…'),
                "{w}: {line}"
            );
        }
        // L3: the Correlation RTT lane never doubles the right border.
        for (w, h) in [(100, 30), (160, 45), (200, 55)] {
            let f = crate::ui::render_to_string(get("correlation"), w, h);
            assert!(
                f.lines().all(|l| !l.trim_end().ends_with("││")),
                "{w}x{h}\n{f}"
            );
        }
        // L4: MAP at 200x50 keeps the inspector of the selected node.
        let f = crate::ui::render_to_string(get("topology-map"), 200, 50);
        assert!(f.contains("INSPECTOR"), "{f}");
        // L5: PATH names ordered logical relationships, not a route.
        let mut a = path_state("completed");
        a.net.topo.view = TopoView::Path;
        let f = crate::ui::render_to_string(&a, 140, 40);
        assert!(f.contains("ordered logical relationships"), "{f}");
    }

    /// PATH names the protocol and port of every other destination, and a
    /// long evidence line wraps instead of being cut.
    #[test]
    fn path_names_protocol_and_port() {
        let mut a = base_app();
        a.net.target("192.0.2.12").unwrap();
        a.net.cycle(true);
        for host in ["192.0.2.12", "192.0.2.11", "192.0.2.10"] {
            if host == "192.0.2.11" {
                a.net.cycle(true);
            }
            a.net.target(host).unwrap();
            for i in 1..=5u32 {
                let s = sample(
                    &a,
                    3,
                    i,
                    1_000_000 + u64::from(i) * 1000,
                    crate::network::ProbeOutcome::Success,
                    Some(20.0),
                );
                a.net.ingest(s);
            }
        }
        recorded(&mut a, 1_010_000);
        a.net.page = 3;
        a.net.topo.view = crate::network::view::TopoView::Path;
        let f = crate::ui::render_to_string(&a, 160, 45);
        assert!(f.contains("192.0.2.11 · icmp"), "{f}");
        assert!(f.contains("192.0.2.12 · tcp/443"), "{f}");
    }

    /// HOST B: the RX and TX charts sit in one lower row with one height,
    /// so their bodies and time axes line up.
    #[test]
    fn host_b_charts_share_one_row() {
        let mut a = rich_app();
        a.net.page = 3;
        a.net.topo.view = crate::network::view::TopoView::Host;
        let t0 = a.net.host.as_ref().unwrap().at_ms;
        for k in 1..=12u64 {
            a.net
                .set_host(host_facts(t0 + k * 5000, 1_000_000 + k * k * 900_000));
        }
        for (w, h) in [(120, 34), (160, 45), (200, 55)] {
            let frame = crate::ui::render_to_string(&a, w, h);
            let rows: Vec<&str> = frame.lines().collect();
            let rx = rows.iter().position(|l| l.contains(" RX · Mbps"));
            let tx = rows.iter().position(|l| l.contains(" TX · Mbps"));
            assert!(
                rx.is_some() && rx == tx,
                "{w}x{h} RX {rx:?} TX {tx:?}\n{frame}"
            );
            // Equal bodies: the two charts end on one shared time-axis row.
            let r = rx.unwrap();
            let axis = rows[r..]
                .iter()
                .filter(|l| l.matches("Mbps").count() == 2 && l.contains(" 0"))
                .count()
                + rows[r..]
                    .iter()
                    .filter(|l| l.matches("ago").count() >= 2 || l.matches("min").count() >= 2)
                    .count();
            assert!(axis >= 1, "{w}x{h}: one shared time axis row\n{frame}");
            let detail = rows.iter().position(|l| l.contains("DETAIL "));
            let routes = rows
                .iter()
                .position(|l| l.contains("ROUTES AND NEIGHBOURS"));
            assert_eq!(detail, routes, "{w}x{h}: DETAIL and ROUTES on one row");
        }
    }

    /// Writes every `workspaces()` entry at each size in `SIZES` in each
    /// glyph mode, plus named states, as text and as coloured HTML into the
    /// directory named by `ROUTWATCH_FRAMES_DIR`. Unset, it does nothing.
    /// Run with `-- --ignored`; the frames are evidence for review, and
    /// `frame_matrix_states_hold` below is the gate.
    #[test]
    #[ignore = "writes review frames; run by hand with ROUTWATCH_FRAMES_DIR"]
    fn frame_matrix() {
        use crate::theme::GraphStyle;
        use crate::ui::plot::Glyphs;
        let Some(dir) = std::env::var_os("ROUTWATCH_FRAMES_DIR") else {
            return;
        };
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        const SIZES: [(u16, u16); 7] = [
            (80, 24),
            (100, 30),
            (120, 34),
            (140, 40),
            (160, 45),
            (200, 50),
            (200, 55),
        ];
        let modes = [
            ("portable", Glyphs::Portable, GraphStyle::Braille),
            ("enhanced", Glyphs::Enhanced, GraphStyle::Braille),
            ("ascii", Glyphs::Ascii, GraphStyle::Ascii),
        ];
        let mut n = 0;
        // The router read is dated 1.42 s before each frame, so its age
        // reads `1.4 s` and `1s` on every run however long the frames before
        // took (a frame renders in well under the 30 ms of slack).
        // A saved test the fixture ends "now" is dated 150 s back, inside
        // the `2m ago` band, so a second that ticks during the matrix never
        // turns `0s ago` into `1s ago`.
        let fresh = |app: &mut crate::app::App| {
            if app.last_ok.is_some() {
                app.last_ok =
                    std::time::Instant::now().checked_sub(std::time::Duration::from_millis(1420));
            }
            let now_s = app.net.now() / 1000;
            for e in &mut app.history {
                if now_s.saturating_sub(e.ended_unix) < 60 {
                    let span = e.ended_unix.saturating_sub(e.started_unix);
                    e.ended_unix = now_s - 150;
                    e.started_unix = e.ended_unix.saturating_sub(span);
                }
            }
        };
        let write = |app: &mut crate::app::App, stem: String, w: u16, h: u16| {
            fresh(app);
            let text = crate::ui::render_to_string(app, w, h);
            std::fs::write(dir.join(format!("{stem}.txt")), text).unwrap();
            fresh(app);
            std::fs::write(dir.join(format!("{stem}.html")), html(app, w, h)).unwrap();
        };
        for (mode, glyphs, graph) in modes {
            for (name, mut app) in workspaces(rich_app()) {
                app.net.glyphs = glyphs;
                app.graph = graph;
                for (w, h) in SIZES {
                    write(&mut app, format!("{mode}-{name}-{w}x{h}"), w, h);
                    n += 1;
                }
            }
            for (name, mut app) in states() {
                app.net.glyphs = glyphs;
                app.graph = graph;
                // Narrow, normal and wide: the inspectors at both ends.
                for (w, h) in [(80, 24), (120, 34), (200, 55)] {
                    write(&mut app, format!("state-{mode}-{name}-{w}x{h}"), w, h);
                }
            }
        }
        assert_eq!(n, modes.len() * SIZES.len() * workspaces(rich_app()).len());
    }

    /// One frame as an HTML page: every cell with its foreground colour and
    /// weight, on the page background, so glyphs and colours can be checked
    /// by eye without a terminal.
    fn html(app: &crate::app::App, w: u16, h: u16) -> String {
        use ratatui::style::{Color, Modifier};
        let backend = ratatui::backend::TestBackend::new(w, h);
        let mut term = ratatui::Terminal::new(backend).unwrap();
        term.draw(|f| crate::ui::draw(f, app)).unwrap();
        let buf = term.backend().buffer().clone();
        let hex = |c: Color| match c {
            Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
            Color::Black => "#000000".into(),
            Color::Red => "#c62828".into(),
            Color::Green => "#4caf50".into(),
            Color::Yellow => "#d4a017".into(),
            Color::Blue => "#4a7bd0".into(),
            Color::Cyan => "#3fb5c4".into(),
            Color::Gray => "#a0a0a0".into(),
            Color::DarkGray => "#5c5c5c".into(),
            Color::LightRed => "#ef5350".into(),
            Color::LightGreen => "#81c784".into(),
            Color::LightYellow => "#ffe082".into(),
            Color::LightBlue => "#90caf9".into(),
            Color::LightCyan => "#80deea".into(),
            Color::White => "#ffffff".into(),
            Color::Indexed(i) => format!("#{0:02x}{0:02x}{0:02x}", i),
            _ => "#d0d0d0".into(),
        };
        let mut out = String::from(
            "<!doctype html><meta charset=utf-8><body style=\"background:#101010;margin:8px\"><pre style=\"font:13px/1.2 monospace;color:#d0d0d0\">",
        );
        for y in 0..h {
            for x in 0..w {
                let c = &buf[(x, y)];
                let s = c.symbol();
                let s = match s {
                    "<" => "&lt;",
                    ">" => "&gt;",
                    "&" => "&amp;",
                    s => s,
                };
                let bold = if c.modifier.contains(Modifier::BOLD) {
                    "font-weight:bold;"
                } else {
                    ""
                };
                let rev = c.modifier.contains(Modifier::REVERSED);
                let (fg, bg) = if rev {
                    (Color::Black, c.fg)
                } else {
                    (c.fg, c.bg)
                };
                let bg = match bg {
                    Color::Reset => String::new(),
                    b => format!("background:{};", hex(b)),
                };
                let fg = match fg {
                    Color::Reset => String::new(),
                    f => format!("color:{};", hex(f)),
                };
                if fg.is_empty() && bg.is_empty() && bold.is_empty() {
                    out.push_str(s);
                } else {
                    out.push_str(&format!("<span style=\"{fg}{bg}{bold}\">{s}</span>"));
                }
            }
            out.push('\n');
        }
        out.push_str("</pre>");
        out
    }

    /// The states the matrix shows hold their labels: no LIVE without a
    /// run, no empty 0 to 1 ms chart, REPLAY in a replay.
    #[test]
    fn frame_matrix_states_hold() {
        for (name, app) in states() {
            let text = crate::ui::render_to_string(&app, 120, 34);
            assert!(!text.contains("LIVE"), "{name} claims LIVE");
            assert!(!text.contains("0-1 ms"), "{name} draws an empty scale");
            if name == "correlation-selected-event" {
                let stale = app.refresh_ms.max(2000).saturating_mul(3);
                let k = app.net.event.expect("an event is selected");
                let at = app.net.marks(stale)[k].at_ms;
                let (lo, hi) = app.net.bounds();
                assert!(
                    (lo..=hi).contains(&at),
                    "the selected event is in the window"
                );
                for (w, h) in [
                    (80, 24),
                    (100, 30),
                    (120, 34),
                    (140, 40),
                    (160, 45),
                    (200, 50),
                    (200, 55),
                ] {
                    let text = crate::ui::render_to_string(&app, w, h);
                    for empty in [
                        " No events in window · w widens it",
                        " No events of this filter in window · f changes it",
                    ] {
                        assert!(
                            !text.contains(empty),
                            "{w}x{h} says {empty:?} beside a selection"
                        );
                    }
                }
            }
            if name.starts_with("replay") {
                // A pinned replay says PINNED and names the replay beside it.
                assert!(
                    text.contains("REPLAY recorded") || text.contains("PINNED Replay recorded"),
                    "{name}"
                );
            }
        }
        for (name, app) in workspaces(rich_app()) {
            for (w, h) in [(80, 24), (200, 55)] {
                let text = crate::ui::render_to_string(&app, w, h);
                assert!(
                    !text.contains("LIVE"),
                    "{name} {w}x{h} claims LIVE in a replay"
                );
                assert!(!text.contains('\u{2014}'), "{name}");
                if name == "topology-host" {
                    assert!(
                        text.contains("10.0.2.15"),
                        "the address is whole at {w}x{h}"
                    );
                }
            }
        }
    }

    /// The Topology page is the Network workspace that prints the router's
    /// address (Overview B names the router by model). Unmasked it is there in
    /// the page body, masked it is gone from the whole frame. The Dense view
    /// draws the compact Network tab instead; the CLI test covers it.
    #[test]
    fn topology_redact_hides_the_router_address() {
        const ADDR: &str = "10.250.77.31";
        {
            let view = crate::app::View::Full;
            let mut app = rich_app();
            app.snap.as_mut().expect("a snapshot").router = ADDR.into();
            app.view = view;
            app.net.page = 3;
            for hide in [false, true] {
                app.hide_router = hide;
                let text = crate::ui::render_to_string(&app, 200, 55);
                let body: Vec<&str> = text.lines().collect();
                let body = body[..body.len() - 1].join("\n");
                assert!(body.contains("TOPOLOGY"), "{view:?} {hide}: the page drew");
                if hide {
                    assert!(!text.contains(ADDR), "{view:?}: masked frame leaks\n{text}");
                } else {
                    assert!(
                        body.contains(ADDR),
                        "{view:?}: the page body names the router\n{text}"
                    );
                }
            }
        }
    }

    #[test]
    fn host_b_boxes_per_size() {
        let mut app = rich_app();
        app.net.page = 3;
        app.net.topo.view = crate::network::view::TopoView::Host;
        let t0 = app.net.host.as_ref().unwrap().at_ms;
        for k in 1..=12u64 {
            app.net
                .set_host(host_facts(t0 + k * 5000, 1_000_000 + k * 6_250_000));
        }
        for (w, h) in [(80, 24), (100, 30)] {
            let text = crate::ui::render_to_string(&app, w, h);
            assert!(
                text.contains(" IFACE ") && !text.contains("INTERFACES ·"),
                "{w}x{h}\n{text}"
            );
        }
        for (w, h) in [(120, 34), (140, 40), (160, 45), (200, 50), (200, 55)] {
            let text = crate::ui::render_to_string(&app, w, h);
            for want in [
                "INTERFACES · 3 read",
                "DETAIL eth0 · ethernet",
                "ROUTES AND NEIGHBOURS",
                "IPv4 default          10.0.2.1",
                "IPv4 default          10.10.8.1",
                "NEIGHBOURS (2)",
                "SOURCE SELECTION",
                "to 192.0.2.10 the route picks 10.0.2.15 on eth0",
                "eth0 RX · Mbps",
            ] {
                assert!(text.contains(want), "{w}x{h} lacks {want:?}\n{text}");
            }
            // 6.25 MB per 5 s is 10 Mbit/s on eth0, shown as a rate, not a zero.
            assert!(text.contains("10.0"), "{w}x{h}\n{text}");
            assert!(!text.contains("No rate yet"), "{w}x{h}\n{text}");
        }
        // The defaults the panel lists are the host's own, lowest metric first.
        let h = app.net.host.as_ref().unwrap();
        let d: Vec<u32> = h.defaults4().iter().map(|r| r.metric).collect();
        assert_eq!(d, [100, 600]);
        assert!(h.defaults6().is_empty());
    }

    pub(crate) const PATH_STATES: [&str; 10] = [
        "idle",
        "ready",
        "tool-unavailable",
        "running",
        "completed",
        "partial",
        "cancelled",
        "timed-out",
        "failed",
        "replay-unavailable",
    ];

    /// The PATH A states over the replay fixture's facts. A live state drops
    /// the replay; the trace result is what the bounded run hands back
    /// (`trace_result`), the running state what `trace` leaves behind.
    pub(crate) fn path_state(state: &str) -> crate::app::App {
        use crate::network::host::Hop;
        use crate::network::view::trace_result;
        use crate::network::ProbeOutcome as O;
        let mut a = rich_app();
        a.net.page = 3;
        a.net.topo.view = crate::network::view::TopoView::Path;
        if state != "replay-unavailable" {
            a.net.replay = None;
            a.net.preview = false;
        }
        let host = "192.0.2.10".to_string();
        let hop = |ttl: u8, addr: Option<&str>, rtt: Option<f64>| Hop {
            ttl,
            addr: addr.map(str::to_string),
            rtt_ms: rtt,
        };
        let hops = vec![
            hop(1, Some("10.0.2.1"), Some(0.6)),
            hop(2, None, None),
            hop(3, Some("198.51.100.1"), Some(14.2)),
        ];
        match state {
            "idle" => {
                a.net = crate::network::view::NetworkView::default();
                a.net.page = 3;
                a.net.topo.view = crate::network::view::TopoView::Path;
            }
            "running" => a.net.topo.tracing = Some(host),
            "completed" => {
                let mut h = hops.clone();
                h.push(hop(4, Some("192.0.2.10"), Some(23.1)));
                a.net.topo.trace = Some((host, Ok(h)));
            }
            "partial" => a.net.topo.trace = Some((host, Ok(hops))),
            "tool-unavailable" => {
                a.net.topo.trace = Some((host, trace_result(Some(O::ToolUnavailable), "")))
            }
            "cancelled" => a.net.topo.trace = Some((host, trace_result(Some(O::Cancelled), ""))),
            "timed-out" => a.net.topo.trace = Some((host, trace_result(Some(O::Timeout), ""))),
            "failed" => a.net.topo.trace = Some((host, trace_result(Some(O::InternalError), ""))),
            _ => {}
        }
        a
    }

    #[test]
    fn path_states_render() {
        for state in PATH_STATES {
            for (w, h) in [(80, 24), (120, 34), (160, 45)] {
                let a = path_state(state);
                let text = crate::ui::render_to_string(&a, w, h);
                let want = match state {
                    "idle" => "Select a target on Latency first",
                    "ready" => "Hop listing: not run · g runs tracepath once",
                    "tool-unavailable" => "tracepath is not installed",
                    "running" => "running (bounded 30 s) · x cancel",
                    "completed" => "completed, 4 hops, target reached",
                    "partial" => "partial, 3 hops, the target did not answer",
                    "cancelled" => "cancelled, nothing kept",
                    "timed-out" => "Timed out after 30 s",
                    "failed" => "Hop listing: Failed:",
                    "replay-unavailable" => "not available in a replay or preview",
                    _ => unreachable!(),
                };
                assert!(text.contains(want), "{state} {w}x{h}\n{text}");
                if state != "idle" {
                    assert!(text.contains("the router is not assumed to be the gateway"));
                }
                // Only a run that reached the target measures the last link.
                let last = path_segments(&a).last().map(|s| s.evidence);
                if state == "completed" {
                    assert_eq!(last, Some(Evidence::Measured), "{state}");
                } else if state != "idle" {
                    assert_eq!(last, Some(Evidence::Unavailable), "{state}");
                }
            }
        }
        // A timeout after some hops keeps them: a partial path, not an error.
        let kept = crate::network::view::trace_result(
            Some(crate::network::ProbeOutcome::Timeout),
            " 1?: [LOCALHOST]                      pmtu 1500\n 1:  10.0.2.1                                              0.612ms\n",
        );
        assert_eq!(kept.map(|h| h.len()), Ok(1));
    }

    #[test]
    fn path_a_boxes_per_size() {
        let mut a = path_state("completed");
        for (w, h, lower) in [
            (80, 24, false),
            (100, 30, false),
            (120, 34, false),
            (140, 40, true),
            (160, 45, true),
            (200, 50, true),
            (200, 55, true),
        ] {
            let text = crate::ui::render_to_string(&a, w, h);
            for want in ["PATH · 192.0.2.10", "end to end: ICMP P50", "[?]"] {
                assert!(text.contains(want), "{w}x{h} {want}\n{text}");
            }
            assert_eq!(
                text.contains("SEGMENT 1 EVIDENCE"),
                lower,
                "{w}x{h}\n{text}"
            );
            assert_eq!(
                text.contains("END TO END · 192.0.2.10"),
                lower,
                "{w}x{h}\n{text}"
            );
            // The chain across the top from 120 columns.
            assert_eq!(text.contains("[R] router"), w >= 120, "{w}x{h}\n{text}");
        }
        // `>` walks the segments; the evidence box follows.
        for _ in 0..2 {
            assert!(topo_key(&mut a, KeyCode::Char('>')));
        }
        let text = crate::ui::render_to_string(&a, 160, 45);
        assert!(text.contains("SEGMENT 3 EVIDENCE · unverified"), "{text}");
        assert!(text.contains("HOPS (tracepath"), "{text}");
        for _ in 0..20 {
            topo_key(&mut a, KeyCode::Char('>'));
        }
        assert_eq!(a.net.topo.segment, path_segments(&a).len() - 1);
        topo_key(&mut a, KeyCode::Char('<'));
        assert_eq!(a.net.topo.segment, path_segments(&a).len() - 2);
    }

    #[test]
    fn map_a_boxes_per_size() {
        let mut app = rich_app();
        app.net.page = 3;
        app.net.topo.view = crate::network::view::TopoView::Map;
        let layered =
            "TOPOLOGY · layered: host > interfaces > gateways > router > access > upstream";
        for (w, h) in [(80, 24), (100, 30)] {
            let text = crate::ui::render_to_string(&app, w, h);
            assert!(
                !text.contains(layered),
                "{w}x{h}: the tree is the compact fallback"
            );
        }
        for (w, h, lower) in [
            (120, 34, false),
            (140, 40, true),
            (160, 45, true),
            (200, 50, true),
            (200, 55, true),
        ] {
            let text = crate::ui::render_to_string(&app, w, h);
            for want in [
                layered,
                "┏>HOST",
                "IFACE",
                "GATEWAY",
                "ROUTER",
                "RADIO",
                "OPERATOR",
                "path to selection",
                "[M R O L ? S] evidence tag",
            ] {
                assert!(text.contains(want), "{w}x{h} lacks {want:?}\n{text}");
            }
            for want in ["RELATIONSHIPS OF THIS HOST", "CLIENT INVENTORY"] {
                assert_eq!(text.contains(want), lower, "{w}x{h} {want:?}\n{text}");
            }
            // The gateway is never drawn as the CPE: the router box says
            // how it is known, here without a linking table entry.
            assert!(text.contains("[?]"), "{w}x{h}\n{text}");
            assert!(!text.contains('\u{2014}'));
        }
    }

    #[test]
    fn map_a_100_clients() {
        let mut app = rich_app();
        app.net.page = 3;
        let snap = app.snap.as_mut().unwrap();
        let first = snap.clients[0].clone();
        snap.clients = (0..100)
            .map(|i| {
                let mut c = first.clone();
                c.name = Some(format!("client-{i:03}"));
                c.ip = Some(format!("198.51.100.{}", i + 1));
                c
            })
            .collect();
        let wired = snap.wired_hosts.as_ref().map_or(0, |v| v.len());
        let total = 100 + wired;
        let text = crate::ui::render_to_string(&app, 200, 55);
        assert!(
            text.contains(&format!("router lists {total} clients")),
            "{text}"
        );
        assert!(text.contains(&format!("{total} listed in all")), "{text}");
        assert!(
            text.contains("CLIENTS 100") && text.matches("CLIENTS").count() <= 4,
            "clients stay in their group boxes\n{text}"
        );
        let placed = map_layers(&model(&app), 4);
        assert!(
            placed.len() < 20,
            "{} boxes for {total} clients",
            placed.len()
        );
    }

    /// A replay position at `at_ms` whose recording carried network data,
    /// as `replay_frame` marks it.
    fn recorded(app: &mut crate::app::App, at_ms: u64) {
        let none = crate::network::radio::NetworkAppendix::new(Vec::new(), Vec::new());
        app.net.replay_frame(at_ms / 1000, Some(&none));
    }

    fn base_app() -> crate::app::App {
        let snap: crate::model::Snapshot =
            serde_json::from_str(include_str!("../../fixtures/sample-snapshot.json")).unwrap();
        let mut app = crate::app::App::new(
            crate::theme::by_name("dark"),
            crate::theme::GraphStyle::Braille,
            crate::app::View::Full,
            100,
            2000,
        );
        app.on_snapshot(snap, 432);
        app.tab = crate::app::Tab::Network;
        app.net.classic = false;
        app.net.preview = true;
        app
    }

    fn sample(
        app: &crate::app::App,
        run: u64,
        seq: u32,
        at: u64,
        outcome: crate::network::ProbeOutcome,
        rtt: Option<f64>,
    ) -> crate::network::NetworkSample {
        let k = app.net.key().unwrap();
        crate::network::NetworkSample::new(
            crate::network::ProbeRunId(run),
            seq,
            k.target.clone(),
            None,
            k.kind,
            crate::network::MeasureSource::Replay,
            crate::network::MeasurePhase::Standalone,
            at,
            0,
            outcome,
            rtt,
        )
    }

    /// A replayed hour: 300 attempts, a loss burst, a spike, a gap.
    fn rich_app() -> crate::app::App {
        use crate::network::ProbeOutcome::*;
        let mut app = base_app();
        app.net.target("192.0.2.10").unwrap();
        let t0 = 1_800_000_000_000u64;
        for i in 1..=300u32 {
            if (200..215).contains(&i) {
                continue;
            }
            let (o, r) = match i {
                90..=94 => (NoReply, None),
                150 => (Success, Some(140.0)),
                _ => (Success, Some(18.0 + f64::from(i % 17) * 0.7)),
            };
            let s = sample(&app, 1, i, t0 + u64::from(i) * 1000, o, r);
            app.net.ingest(s);
        }
        app.net.set_host(host_facts(t0, 1_000_000));
        recorded(&mut app, t0 + 301_000);
        app
    }

    #[test]
    fn topology_wide_frames_show_the_selected_node() {
        let map = workspaces(rich_app())
            .into_iter()
            .find(|w| w.0 == "topology-map")
            .unwrap()
            .1;
        let text = crate::ui::render_to_string(&map, 200, 55);
        for want in [
            "path to selection This host",
            "selected This host",
            "RELATIONSHIPS OF THIS HOST",
        ] {
            assert!(text.contains(want), "{want}\n{text}");
        }
        let small = crate::ui::render_to_string(&map, 100, 30);
        assert!(
            !small.contains("path to selection"),
            "below 120 columns the tree is the map"
        );
    }

    fn workspaces(app: crate::app::App) -> Vec<(&'static str, crate::app::App)> {
        let at = |page: usize, view: Option<crate::network::view::TopoView>| {
            let mut a = clone_view(&app);
            a.net.page = page;
            if let Some(v) = view {
                a.net.topo.view = v;
            }
            a
        };
        use crate::network::view::TopoView;
        vec![
            ("overview", at(0, None)),
            ("latency", at(1, None)),
            ("speed", {
                let mut a = at(2, None);
                crate::ui::network::speed_fixture(&mut a, "ready");
                a
            }),
            ("topology-map", at(3, Some(TopoView::Map))),
            ("topology-host", at(3, Some(TopoView::Host))),
            ("topology-path", at(3, Some(TopoView::Path))),
            ("correlation", at(4, None)),
            ("diagnostics", at(5, None)),
        ]
    }

    /// `App` is not `Clone`; rebuild it and copy the measured state.
    fn clone_view(src: &crate::app::App) -> crate::app::App {
        let mut a = base_app();
        if let Some(k) = src.net.key() {
            a.net.target(&k.target.host).unwrap();
        }
        for s in src.net.all_samples() {
            a.net.ingest(s.clone());
        }
        if let Some(h) = src.net.host.clone() {
            a.net.set_host(h);
        }
        if let Some(at) = src.net.replay {
            recorded(&mut a, at);
        }
        a
    }

    fn states() -> Vec<(&'static str, crate::app::App)> {
        use crate::network::ProbeOutcome::*;
        let mut out = Vec::new();
        let mut empty = base_app();
        empty.net.page = 1;
        out.push(("empty-latency", empty));
        let mut ready = base_app();
        ready.net.target("192.0.2.10").unwrap();
        ready.net.page = 1;
        out.push(("ready-latency", ready));
        let mut zero = base_app();
        zero.net.target("192.0.2.10").unwrap();
        for i in 1..=30u32 {
            let rtt = if i % 2 == 0 { 0.004 } else { 0.0 };
            let s = sample(
                &zero,
                2,
                i,
                1_000_000 + u64::from(i) * 1000,
                Success,
                Some(rtt),
            );
            zero.net.ingest(s);
        }
        recorded(&mut zero, 1_031_000);
        zero.net.page = 1;
        out.push(("replay-zero-and-sub-ms", zero));
        let mut lost = base_app();
        lost.net.target("192.0.2.10").unwrap();
        for i in 1..=60u32 {
            let s = sample(&lost, 3, i, 1_000_000 + u64::from(i) * 1000, NoReply, None);
            lost.net.ingest(s);
        }
        recorded(&mut lost, 1_061_000);
        lost.net.page = 1;
        out.push(("replay-all-lost", lost));
        let mut hist = rich_app();
        hist.net.page = 1;
        hist.net.pin_near(1_800_000_100_000);
        out.push(("replay-historical-cursor", hist));
        // Three targets with replies in the same window: Latency C strips.
        let mut multi = base_app();
        for (k, host) in ["192.0.2.11", "192.0.2.12", "192.0.2.10"]
            .iter()
            .enumerate()
        {
            multi.net.target(host).unwrap();
            for i in 1..=60u32 {
                let rtt = 10.0 * (k as f64 + 1.0) + f64::from(i % 5);
                let s = sample(
                    &multi,
                    10 + k as u64,
                    i,
                    1_000_000 + u64::from(i) * 1000,
                    Success,
                    Some(rtt),
                );
                multi.net.ingest(s);
            }
        }
        recorded(&mut multi, 1_061_000);
        multi.net.page = 1;
        out.push(("latency-multi-target", multi));
        // An event selected on Correlation through the walk the keys use:
        // `>` lands on the newest, then `<` back to the middle of the list.
        let mut ev = rich_app();
        ev.net.page = 4;
        let stale = ev.refresh_ms.max(2000).saturating_mul(3);
        ev.net.step_event(false, stale);
        for _ in 0..ev.net.event_list(stale).len() / 2 {
            ev.net.step_event(true, stale);
        }
        out.push(("correlation-selected-event", ev));
        // The Design C states of Speed & Quality, fed through the run's own
        // entry points.
        for state in [
            "ready",
            "idle",
            "download",
            "upload",
            "completed",
            "cancelled",
            "failed",
            "historical",
            "partial",
            "recovery",
        ] {
            let mut a = base_app();
            a.net.page = 2;
            crate::ui::network::speed_fixture(&mut a, state);
            out.push((
                Box::leak(format!("speed-{state}").into_boxed_str()) as &str,
                a,
            ));
        }
        // HOST B with a minute of interface rates.
        let mut a = rich_app();
        a.net.page = 3;
        a.net.topo.view = crate::network::view::TopoView::Host;
        let t0 = a.net.host.as_ref().unwrap().at_ms;
        for k in 1..=12u64 {
            a.net
                .set_host(host_facts(t0 + k * 5000, 1_000_000 + k * k * 900_000));
        }
        out.push(("topology-host-rates", a));
        for state in PATH_STATES {
            out.push((
                Box::leak(format!("path-{state}").into_boxed_str()) as &str,
                path_state(state),
            ));
        }
        out.extend(scenario_states());
        out
    }

    /// The closure scenarios, each through the entry points a run uses.
    fn scenario_states() -> Vec<(&'static str, crate::app::App)> {
        use crate::network::ProbeOutcome::*;
        use crate::speedtest::{Phase, SpeedProgress};
        let mut out = Vec::new();
        let prog = |phase, bytes| SpeedProgress {
            phase,
            bytes,
            rate_bps: 0.0,
        };
        // A speed test whose counter falls to zero and climbs again.
        let mut a = base_app();
        a.net.page = 2;
        let (run, _, _) = a.start_speed_test();
        for (at, b) in [(0, 10), (1000, 1_000_010), (1500, 3_000_010), (1600, 0)] {
            a.on_speed_progress_at(run, prog(Phase::Download, b), at);
        }
        for k in 1..=6u64 {
            a.on_speed_progress_at(run, prog(Phase::Download, k * 900_000), 1600 + k * 400);
        }
        out.push(("speed-counter-reset", a));
        // A download cut by an error halfway: failed, with what it measured.
        let mut a = base_app();
        a.net.page = 2;
        let (run, _, _) = a.start_speed_test();
        for k in 0..=8u64 {
            a.on_speed_progress_at(run, prog(Phase::Download, k * 1_300_000), k * 250);
        }
        a.on_speed_done(run, Err("connection reset".into()));
        out.push(("speed-failed-partial", a));
        // Ticks at uneven intervals and small positive rates.
        for (name, scale) in [
            ("speed-uneven-intervals", 900_000u64),
            ("speed-small-rates", 4_000),
        ] {
            let mut a = base_app();
            a.net.page = 2;
            let (run, _, _) = a.start_speed_test();
            let mut at = 0;
            let mut bytes = 0;
            for k in 0..14u64 {
                at += [100, 900, 250, 1300, 400][(k % 5) as usize];
                bytes += scale * (1 + k % 3);
                a.on_speed_progress_at(run, prog(Phase::Download, bytes), at);
            }
            out.push((name, a));
        }
        // A saved run with no upload next to a completed one.
        let mut a = base_app();
        a.net.page = 2;
        crate::ui::network::speed_fixture(&mut a, "completed");
        let mut e = crate::history::Entry::blank();
        e.download_bps = 61e6;
        e.started_unix = a.history[0].started_unix.saturating_sub(3600);
        e.ended_unix = e.started_unix + 12;
        a.history.push(e);
        out.push(("speed-missing-upload", a));
        // Overview with a pinned sample, and with readings older than its
        // fifteen-minute trends.
        let mut a = rich_app();
        a.net.page = 0;
        a.net.pin_near(1_800_000_100_000);
        out.push(("overview-pinned", a));
        let mut a = base_app();
        a.net.target("192.0.2.10").unwrap();
        for i in 1..=20u32 {
            let s = sample(
                &a,
                4,
                i,
                1_000_000 + u64::from(i) * 1000,
                Success,
                Some(21.0),
            );
            a.net.ingest(s);
        }
        recorded(&mut a, 1_000_000 + 40 * 60_000);
        a.net.page = 0;
        out.push(("overview-empty-recent", a));
        // One target measured with ICMP and with TCP.
        let mut a = base_app();
        a.net.target("192.0.2.10").unwrap();
        for (run, rtt) in [(5u64, 18.0), (6, 31.0)] {
            if run == 6 {
                a.net.cycle(true);
                a.net.target("192.0.2.10").unwrap();
            }
            for i in 1..=40u32 {
                let s = sample(
                    &a,
                    run,
                    i,
                    1_000_000 + u64::from(i) * 1000,
                    Success,
                    Some(rtt + f64::from(i % 4)),
                );
                a.net.ingest(s);
            }
        }
        recorded(&mut a, 1_041_000);
        a.net.page = 1;
        out.push(("latency-multi-protocol", a));
        // An RTT spread of 129 to 187 ms on its adaptive range, then the
        // same series on the full range (`f`).
        for (name, full) in [
            ("latency-adaptive-range", false),
            ("latency-full-range", true),
        ] {
            let mut a = base_app();
            a.net.target("192.0.2.10").unwrap();
            for i in 1..=90u32 {
                let rtt = 129.0 + f64::from((i * 37) % 59) + if i == 60 { 400.0 } else { 0.0 };
                let s = sample(
                    &a,
                    7,
                    i,
                    1_000_000 + u64::from(i) * 1000,
                    Success,
                    Some(rtt),
                );
                a.net.ingest(s);
            }
            recorded(&mut a, 1_091_000);
            a.net.page = 1;
            a.net.full_range = full;
            out.push((name, a));
        }
        // Correlation with replies but no event and no radio lanes.
        let mut a = base_app();
        a.net.target("192.0.2.10").unwrap();
        for i in 1..=60u32 {
            let s = sample(
                &a,
                8,
                i,
                1_000_000 + u64::from(i) * 1000,
                Success,
                Some(19.0 + f64::from(i % 3)),
            );
            a.net.ingest(s);
        }
        recorded(&mut a, 1_061_000);
        a.net.page = 4;
        out.push(("correlation-no-events-missing-lanes", a));
        // Diagnostics after a run of TCP timeouts.
        let mut a = base_app();
        a.net.target("192.0.2.10").unwrap();
        a.net.cycle(true);
        a.net.target("192.0.2.10").unwrap();
        for i in 1..=17u32 {
            let at = 1_000_000 + u64::from(i) * 2000;
            let s = sample(&a, 9, i, at, Timeout, None);
            a.net.ingest(s);
        }
        recorded(&mut a, 1_040_000);
        a.net.page = 5;
        out.push(("diagnostics-repeated-timeouts", a));
        // MAP with a hundred listed clients.
        let mut a = rich_app();
        a.net.page = 3;
        let snap = a.snap.as_mut().unwrap();
        let first = snap.clients[0].clone();
        snap.clients = (0..100)
            .map(|i| {
                let mut c = first.clone();
                c.name = Some(format!("client-{i:03}"));
                c.ip = Some(format!("198.51.100.{}", i + 1));
                c
            })
            .collect();
        out.push(("topology-large-inventory", a));
        out
    }

    /// Draw time of each workspace at each depth below, TestBackend at
    /// 200x55. Run by hand with `--release -- --ignored --nocapture`; the
    /// numbers time the code, not a real terminal.
    #[test]
    #[ignore = "measurement, run by hand"]
    fn frame_timings() {
        use crate::network::ProbeOutcome::Success;
        for depth in [60u32, 300, 900, 4320] {
            let mut app = base_app();
            app.net.target("192.0.2.10").unwrap();
            for i in 1..=depth {
                let s = sample(
                    &app,
                    1,
                    i,
                    1_000_000 + u64::from(i) * 1000,
                    Success,
                    Some(20.0 + f64::from(i % 9)),
                );
                app.net.ingest(s);
            }
            app.net.set_host(host_facts(1_000_000, 1_000_000));
            recorded(&mut app, 1_000_000 + u64::from(depth + 1) * 1000);
            for _ in 0..3 {
                app.net.window();
            }
            for (name, mut a) in workspaces(app) {
                let mut t =
                    ratatui::Terminal::new(ratatui::backend::TestBackend::new(200, 55)).unwrap();
                let mut d = Vec::new();
                for k in 0..60 {
                    a.net.revision += k % 2;
                    let at = std::time::Instant::now();
                    t.draw(|f| crate::ui::draw(f, &a)).unwrap();
                    d.push(at.elapsed().as_micros());
                }
                d.sort_unstable();
                println!(
                    "PERF depth={depth} ws={name} p50_us={} p95_us={} max_us={}",
                    d[30], d[57], d[59]
                );
            }
        }
    }
}
