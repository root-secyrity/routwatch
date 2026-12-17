//! Adaptive panel allocation for the tab bodies.
//!
//! A tab names its panels with a [`PanelSpec`] each and asks [`fit_panels`]
//! how many cells every one of them gets along one axis. The rule, in order:
//!
//! 1. while the minimums do not fit, drop a panel: optional ones first, then
//!    the highest `prio` number, a later panel first on a tie; `prio` 0 stays;
//! 2. a dropped panel comes back, most important first, when its minimum fits
//!    beside the kept minimums;
//! 3. an optional panel that keeps a more important one below its preferred
//!    size gives way, unless that would leave more blank cells than the
//!    starved panels are short, and returns when its minimum fits beside the
//!    preferred sizes of the rest;
//! 4. every kept panel gets its minimum (`prio` 0 panels are squeezed from
//!    the last one when even that does not fit, never below zero);
//! 5. spare cells raise each panel towards its preferred size, one priority
//!    group at a time, one cell per panel per round;
//! 6. what is still spare goes to the panels with a `grow` weight, in
//!    proportion to it, never past `max`; the rest is reported as slack.
//!
//! The sizes are handed to Ratatui as `Constraint::Length` with
//! `Flex::Start`, so the split the engine reports is the split drawn.

use ratatui::layout::{Constraint, Direction, Flex, Layout, Rect};

/// How one panel claims space along an axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct PanelSpec {
    /// The smallest size at which the panel still says something true.
    pub min: u16,
    /// The size at which it shows its whole primary content.
    pub pref: u16,
    /// The size past which it would only add blank rows; `None` for a chart,
    /// whose resolution keeps improving.
    pub max: Option<u16>,
    /// Share of the spare space once every preference is met.
    pub grow: u16,
    /// 0 never drops; a larger number drops earlier.
    pub prio: u8,
    /// Dropped before any panel that is not optional.
    pub optional: bool,
}

impl PanelSpec {
    /// A panel of exactly `rows`, never dropped.
    pub(crate) const fn fixed(rows: u16) -> Self {
        Self {
            min: rows,
            pref: rows,
            max: Some(rows),
            grow: 0,
            prio: 0,
            optional: false,
        }
    }

    /// A panel that shows `need` rows of content: it may shrink to `min`, is
    /// happiest at `need`, and never takes more.
    pub(crate) fn content(min: u16, need: u16, prio: u8) -> Self {
        Self {
            min: min.min(need),
            pref: need,
            max: Some(need),
            grow: 0,
            prio,
            optional: false,
        }
    }

    pub(crate) const fn optional(mut self) -> Self {
        self.optional = true;
        self
    }

    pub(crate) const fn grow(mut self, weight: u16) -> Self {
        self.grow = weight;
        self
    }

    /// Lets the panel grow past `pref` up to `max` (`None` is unbounded).
    pub(crate) const fn up_to(mut self, max: Option<u16>) -> Self {
        self.max = max;
        self
    }
}

/// The size of every panel along the axis (`None` = dropped) and the cells
/// no panel could use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PanelFit {
    pub sizes: Vec<Option<u16>>,
    pub slack: u16,
}

#[derive(Clone, Copy)]
struct Item {
    min: u32,
    pref: u32,
    max: Option<u32>,
    grow: u32,
    prio: u8,
    opt: bool,
}

fn items_of(specs: &[PanelSpec]) -> Vec<Item> {
    specs
        .iter()
        .map(|s| {
            let min = u32::from(s.min);
            let pref = u32::from(s.pref).max(min);
            Item {
                min,
                pref,
                max: s.max.map(|m| u32::from(m).max(pref)),
                grow: u32::from(s.grow),
                prio: s.prio,
                opt: s.optional,
            }
        })
        .collect()
}

/// Allocates `total` cells among `specs`, with `gap` cells between two kept
/// panels. See the module notes for the order of the rules.
pub(crate) fn fit_panels(total: u16, specs: &[PanelSpec], gap: u16) -> PanelFit {
    let items = items_of(specs);
    let n = items.len();
    let total = u32::from(total);
    let gap = u32::from(gap);
    let mut kept = vec![true; n];
    let count = |kept: &[bool]| kept.iter().filter(|k| **k).count() as u32;
    let gaps = |k: u32| gap * k.saturating_sub(1);
    let need = |kept: &[bool]| {
        (0..n)
            .filter(|i| kept[*i])
            .map(|i| items[i].min)
            .sum::<u32>()
            + gaps(count(kept))
    };
    // 1. drop while the minimums do not fit
    let mut dropped: Vec<usize> = Vec::new();
    while need(&kept) > total {
        let mut cand: Vec<usize> = (0..n).filter(|i| kept[*i] && items[*i].prio > 0).collect();
        if cand.is_empty() {
            break;
        }
        cand.sort_by_key(|i| {
            (
                !items[*i].opt,
                std::cmp::Reverse(items[*i].prio),
                std::cmp::Reverse(*i),
            )
        });
        kept[cand[0]] = false;
        dropped.push(cand[0]);
    }
    // 2. back-fill, most important first
    dropped.sort_by_key(|i| (items[*i].prio, *i));
    for &j in &dropped {
        kept[j] = true;
        if need(&kept) > total {
            kept[j] = false;
        }
    }
    // 3. an optional panel that starves a more important one gives way, unless
    // that would leave more blank cells than the starved panels are short:
    // the more important panels take the freed cells up to their `max`, the
    // rest stay at their minimum, and what nobody can take would be blank.
    // A less important panel is not counted against `j`: it gives way first.
    let starves = |kept: &[bool], j: usize| {
        let pj = items[j].prio;
        let mut want = 0u32;
        let mut counted = 0u32;
        let mut cap = 0u32;
        let mut unbounded = false;
        for i in (0..n).filter(|i| kept[*i]) {
            let it = items[i];
            if it.prio < pj {
                want += it.pref;
                counted += 1;
                match it.max {
                    Some(m) => cap += m,
                    None => unbounded = true,
                }
            } else {
                if it.prio == pj {
                    want += it.min;
                    counted += 1;
                }
                if i != j {
                    cap += it.min;
                }
            }
        }
        let short = (want + gaps(counted)).saturating_sub(total);
        let blank = if unbounded {
            0
        } else {
            total.saturating_sub(cap + gaps(count(kept).saturating_sub(1)))
        };
        short > 0 && short >= blank
    };
    let mut shed: Vec<usize> = Vec::new();
    loop {
        let mut cand: Vec<usize> = (0..n)
            .filter(|i| kept[*i] && items[*i].opt && starves(&kept, *i))
            .collect();
        if cand.is_empty() {
            break;
        }
        cand.sort_by_key(|i| (std::cmp::Reverse(items[*i].prio), std::cmp::Reverse(*i)));
        kept[cand[0]] = false;
        shed.push(cand[0]);
    }
    let mut order = shed;
    order.extend(dropped.iter().copied().filter(|i| !kept[*i]));
    order.sort_by_key(|i| (items[*i].prio, *i));
    order.dedup();
    for j in order {
        let k = count(&kept) + 1;
        let s: u32 = (0..n)
            .filter(|i| kept[*i])
            .map(|i| items[i].pref)
            .sum::<u32>()
            + items[j].min;
        if s + gaps(k) <= total {
            kept[j] = true;
        }
    }
    // 4. minimums, squeezing from the last panel when even they do not fit
    let mut size: Vec<Option<u32>> = (0..n).map(|i| kept[i].then_some(items[i].min)).collect();
    let room = total.saturating_sub(gaps(count(&kept)));
    let sum = |size: &[Option<u32>]| size.iter().flatten().sum::<u32>();
    let mut over = sum(&size).saturating_sub(room);
    for s in size.iter_mut().rev() {
        if over == 0 {
            break;
        }
        if let Some(v) = s {
            let cut = over.min(*v);
            *v -= cut;
            over -= cut;
        }
    }
    let mut rem = room.saturating_sub(sum(&size));
    // 5. towards the preferred size, one priority group at a time
    let mut prios: Vec<u8> = (0..n).filter(|i| kept[*i]).map(|i| items[i].prio).collect();
    prios.sort_unstable();
    prios.dedup();
    for p in prios {
        let group: Vec<usize> = (0..n).filter(|i| kept[*i] && items[*i].prio == p).collect();
        let mut moved = true;
        while rem > 0 && moved {
            moved = false;
            for &i in &group {
                if let Some(v) = size[i].as_mut() {
                    if rem > 0 && *v < items[i].pref {
                        *v += 1;
                        rem -= 1;
                        moved = true;
                    }
                }
            }
        }
    }
    // 6. growth by weight (largest remainder by D'Hondt), never past max
    let mut given = vec![0u32; n];
    while rem > 0 {
        let mut best: Option<usize> = None;
        for i in 0..n {
            let it = items[i];
            let Some(v) = size[i] else { continue };
            if it.grow == 0 || it.max.is_some_and(|m| v >= m) {
                continue;
            }
            best = match best {
                None => Some(i),
                Some(b) if it.grow * (given[b] + 1) > items[b].grow * (given[i] + 1) => Some(i),
                keep => keep,
            };
        }
        let Some(b) = best else { break };
        if let Some(v) = size[b].as_mut() {
            *v += 1;
        }
        given[b] += 1;
        rem -= 1;
    }
    let clamp = |v: u32| u16::try_from(v).unwrap_or(u16::MAX);
    PanelFit {
        sizes: size.into_iter().map(|s| s.map(clamp)).collect(),
        slack: clamp(rem),
    }
}

/// Splits `area` along `dir` by the fit: one rect per spec, `None` for a
/// dropped or zero-sized panel. The kept rects start at the area's edge and
/// the slack stays after the last one.
pub(crate) fn place(area: Rect, dir: Direction, fit: &PanelFit, gap: u16) -> Vec<Option<Rect>> {
    let kept: Vec<u16> = fit.sizes.iter().flatten().copied().collect();
    let rects = Layout::new(dir, kept.iter().map(|s| Constraint::Length(*s)))
        .spacing(gap)
        .flex(Flex::Start)
        .split(area);
    let mut next = rects.iter();
    fit.sizes
        .iter()
        .map(|s| {
            let r = s.and_then(|_| next.next().copied());
            r.filter(|r| r.width > 0 && r.height > 0)
        })
        .collect()
}

/// [`fit_panels`] then [`place`] down the rows of `area`.
pub(crate) fn rows(area: Rect, specs: &[PanelSpec], gap: u16) -> Vec<Option<Rect>> {
    let fit = fit_panels(area.height, specs, gap);
    place(area, Direction::Vertical, &fit, gap)
}

/// [`fit_panels`] then [`place`] across the columns of `area`.
pub(crate) fn cols(area: Rect, specs: &[PanelSpec], gap: u16) -> Vec<Option<Rect>> {
    let fit = fit_panels(area.width, specs, gap);
    place(area, Direction::Horizontal, &fit, gap)
}

#[cfg(test)]
mod tests {
    use super::{cols, fit_panels, rows, PanelSpec};
    use ratatui::layout::Rect;

    fn sum(sizes: &[Option<u16>]) -> u32 {
        sizes.iter().flatten().map(|v| u32::from(*v)).sum()
    }

    #[test]
    fn fit_panels_drops_optional_before_squeezing() {
        let specs = [
            PanelSpec::fixed(10),
            PanelSpec::content(4, 8, 1),
            PanelSpec::content(6, 6, 3).optional(),
        ];
        // 10 + 4 + 6 = 20 does not fit 18 with two gaps: the optional panel
        // goes, and the prio 1 panel keeps at least its minimum.
        let fit = fit_panels(18, &specs, 1);
        assert_eq!(fit.sizes[2], None, "{fit:?}");
        assert_eq!(fit.sizes[0], Some(10));
        assert!(fit.sizes[1].is_some_and(|v| v >= 4), "{fit:?}");
        // Prio 0 alone never drops: in 6 cells it is squeezed, not removed.
        let fit = fit_panels(6, &specs, 1);
        assert_eq!(fit.sizes[0], Some(6), "{fit:?}");
        assert_eq!(fit.sizes[1], None);
    }

    #[test]
    fn fit_panels_fills_pref_before_growth() {
        let specs = [
            PanelSpec::content(3, 8, 1),
            PanelSpec {
                min: 4,
                pref: 6,
                max: None,
                grow: 1,
                prio: 2,
                optional: false,
            },
        ];
        // 20 cells, no gap: 8 to the content panel first, 6 to the chart, then
        // the chart alone grows because the content panel has no weight.
        let fit = fit_panels(20, &specs, 0);
        assert_eq!(fit.sizes, vec![Some(8), Some(12)]);
        assert_eq!(fit.slack, 0);
        // 10 cells: both at their minimum (7), the more important first to its
        // preference (+3), the chart stays at its minimum.
        let fit = fit_panels(10, &specs, 0);
        assert_eq!(fit.sizes, vec![Some(6), Some(4)]);
    }

    #[test]
    fn fit_panels_reports_slack_when_every_max_is_met() {
        let specs = [PanelSpec::fixed(5), PanelSpec::content(2, 4, 1)];
        let fit = fit_panels(30, &specs, 1);
        assert_eq!(fit.sizes, vec![Some(5), Some(4)]);
        assert_eq!(fit.slack, 30 - 5 - 4 - 1);
    }

    #[test]
    fn fit_panels_grows_by_weight() {
        let chart = |w| PanelSpec {
            min: 2,
            pref: 2,
            max: None,
            grow: w,
            prio: 1,
            optional: false,
        };
        let fit = fit_panels(34, &[chart(1), chart(3)], 0);
        // 4 minimums, 30 spare split 1:3.
        assert_eq!(fit.sizes, vec![Some(2 + 7), Some(2 + 23)], "{fit:?}");
    }

    #[test]
    fn fit_panels_sweep_keeps_rects_inside() {
        let specs = [
            PanelSpec::fixed(3),
            PanelSpec::content(4, 12, 1).grow(1).up_to(None),
            PanelSpec::content(5, 9, 2),
            PanelSpec::content(6, 10, 3)
                .optional()
                .grow(2)
                .up_to(Some(18)),
            PanelSpec::content(3, 5, 4).optional(),
        ];
        // A row split reads only the height and a column split only the width,
        // so one pass per axis covers every size of 80..=240 x 24..=70.
        for gap in [0u16, 1] {
            for (n, axis) in [(24..=70u16, true), (80..=240u16, false)]
                .into_iter()
                .flat_map(|(r, a)| r.map(move |n| (n, a)))
            {
                let fit = fit_panels(n, &specs, gap);
                let kept = fit.sizes.iter().flatten().count() as u32;
                let gaps = u32::from(gap) * kept.saturating_sub(1);
                assert!(
                    sum(&fit.sizes) + gaps + u32::from(fit.slack) <= u32::from(n),
                    "{n} gap {gap}: {fit:?}"
                );
                if axis {
                    let area = Rect::new(2, 3, 120, n);
                    for r in rows(area, &specs, gap).into_iter().flatten() {
                        assert!(r.y >= area.y && r.bottom() <= area.bottom(), "{n}: {r:?}");
                        assert_eq!(r.width, area.width);
                    }
                } else {
                    let area = Rect::new(2, 3, n, 36);
                    for r in cols(area, &specs, gap).into_iter().flatten() {
                        assert!(r.x >= area.x && r.right() <= area.right(), "{n}: {r:?}");
                        assert_eq!(r.height, area.height);
                    }
                }
            }
        }
    }

    #[test]
    fn an_optional_panel_stays_when_shedding_it_would_leave_blank_cells() {
        // 60 + 1 + 30 = 91 cells do not fit 90, but the inspector stops at 60:
        // dropping the aside would leave 30 blank cells to cure a one-cell
        // shortfall, so the aside stays.
        let specs = [
            PanelSpec::content(46, 60, 1),
            PanelSpec::content(30, 30, 2).optional().grow(1).up_to(None),
        ];
        let fit = fit_panels(90, &specs, 1);
        assert!(fit.sizes[1].is_some(), "{fit:?}");
        assert_eq!(fit.slack, 0, "{fit:?}");
        // A growing neighbour can use the freed cells, so there it gives way.
        let specs = [
            PanelSpec::content(46, 60, 1).up_to(None).grow(1),
            PanelSpec::content(30, 30, 2).optional(),
        ];
        let fit = fit_panels(90, &specs, 1);
        assert_eq!(fit.sizes, vec![Some(90), None], "{fit:?}");
    }

    #[test]
    fn the_least_important_optional_panel_gives_way_first() {
        // 9 + 11 + 3 + 4 = 27 rows for 24: the list and the inspector want
        // their whole content, the activity (prio 3) is more important than
        // the presence (prio 4), so the presence goes and one row stays blank.
        let specs = [
            PanelSpec::content(5, 9, 0),
            PanelSpec::content(5, 11, 1),
            PanelSpec::content(3, 3, 3).optional(),
            PanelSpec::content(4, 4, 4).optional(),
        ];
        let fit = fit_panels(24, &specs, 0);
        assert_eq!(fit.sizes, vec![Some(9), Some(11), Some(3), None], "{fit:?}");
        assert_eq!(fit.slack, 1);
    }

    #[test]
    fn placed_rects_do_not_overlap_and_follow_the_order() {
        let specs = [
            PanelSpec::fixed(3),
            PanelSpec::content(2, 4, 1),
            PanelSpec::content(2, 6, 2).grow(1).up_to(None),
        ];
        let area = Rect::new(0, 0, 40, 30);
        let got: Vec<Rect> = rows(area, &specs, 1).into_iter().flatten().collect();
        assert_eq!(got.len(), 3);
        for pair in got.windows(2) {
            assert!(pair[0].bottom() < pair[1].y, "{got:?}");
        }
        assert_eq!(got[2].bottom(), 30, "the growing panel takes the rest");
    }
}
