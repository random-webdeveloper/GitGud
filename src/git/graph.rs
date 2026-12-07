//! Lane assignment for the commit graph.
//!
//! Rows arrive in topological order (children before parents). Each lane
//! holds the oid of the commit it is "waiting for". A commit takes the first
//! lane waiting for it (or a free one), every other lane waiting for it merges
//! into it, and its parents are routed into lanes below it.

use git2::Oid;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SegKind {
    /// Straight line through the whole row in one lane.
    Through,
    /// From the top edge of `from` lane to the node in `to` lane.
    Top,
    /// From the node in `from` lane to the bottom edge of `to` lane.
    Bottom,
}

#[derive(Clone, Copy, Debug)]
pub struct Segment {
    pub kind: SegKind,
    pub from: u16,
    pub to: u16,
    /// Lane index used for colouring.
    pub color: u16,
    /// Dashed (used for the working-copy connector).
    pub dashed: bool,
}

#[derive(Clone, Debug, Default)]
pub struct GraphRow {
    pub col: u16,
    pub color: u16,
    pub segments: Vec<Segment>,
    pub is_merge: bool,
}

/// `parents[i]` are the parent oids of row `i`; `ids[i]` its id.
/// `dashed_first` marks the edge leaving row 0 as dashed (WIP row).
pub fn layout(ids: &[Oid], parents: &[Vec<Oid>], dashed_first: bool) -> (Vec<GraphRow>, usize) {
    let mut lanes: Vec<Option<Oid>> = Vec::new();
    // colour per lane, so a branch keeps its colour while it lives
    let mut lane_color: Vec<u16> = Vec::new();
    let mut next_color: u16 = 0;
    let mut rows = Vec::with_capacity(ids.len());
    let mut max_lanes = 1;
    // lanes whose incoming edge (from the row above) is dashed
    let mut dashed_lanes: Vec<bool> = Vec::new();

    for (row_ix, (id, parents)) in ids.iter().zip(parents).enumerate() {
        let mut row = GraphRow::default();

        let waiting: Vec<usize> = lanes
            .iter()
            .enumerate()
            .filter_map(|(i, l)| (*l == Some(*id)).then_some(i))
            .collect();

        let col = match waiting.first() {
            Some(&c) => c,
            None => {
                let free = lanes.iter().position(|l| l.is_none());
                let c = free.unwrap_or_else(|| {
                    lanes.push(None);
                    lane_color.push(0);
                    dashed_lanes.push(false);
                    lanes.len() - 1
                });
                lane_color[c] = next_color;
                next_color = next_color.wrapping_add(1);
                c
            }
        };
        row.col = col as u16;
        row.color = lane_color[col];
        row.is_merge = parents.len() > 1;

        // Lines coming from above
        for (i, lane) in lanes.iter().enumerate() {
            let Some(target) = lane else { continue };
            let dashed = dashed_lanes[i];
            if *target == *id {
                row.segments.push(Segment {
                    kind: SegKind::Top,
                    from: i as u16,
                    to: col as u16,
                    color: lane_color[i],
                    dashed,
                });
            } else {
                row.segments.push(Segment {
                    kind: SegKind::Through,
                    from: i as u16,
                    to: i as u16,
                    color: lane_color[i],
                    dashed,
                });
            }
        }
        // Lanes that merged into this commit become free
        for &i in waiting.iter().skip(1) {
            lanes[i] = None;
            dashed_lanes[i] = false;
        }

        // Route parents
        lanes[col] = None;
        let dashed_out = dashed_first && row_ix == 0;
        for (pi, parent) in parents.iter().enumerate() {
            let existing = lanes.iter().position(|l| *l == Some(*parent));
            let target = if pi == 0 {
                match existing {
                    // first parent already tracked elsewhere: join it
                    Some(e) => e,
                    None => {
                        lanes[col] = Some(*parent);
                        col
                    }
                }
            } else {
                match existing {
                    Some(e) => e,
                    None => {
                        let free = lanes.iter().position(|l| l.is_none());
                        let c = free.unwrap_or_else(|| {
                            lanes.push(None);
                            lane_color.push(0);
                            dashed_lanes.push(false);
                            lanes.len() - 1
                        });
                        lanes[c] = Some(*parent);
                        lane_color[c] = next_color;
                        next_color = next_color.wrapping_add(1);
                        c
                    }
                }
            };
            if target == col {
                dashed_lanes[col] = dashed_out;
            }
            row.segments.push(Segment {
                kind: SegKind::Bottom,
                from: col as u16,
                to: target as u16,
                color: if pi == 0 { lane_color[col] } else { lane_color[target] },
                dashed: dashed_out,
            });
        }

        // Pass-through lines also continue below: Through segments already
        // cover full height, nothing more to do.

        // Trim trailing empty lanes so the graph does not grow forever
        while lanes.len() > 1 && lanes.last() == Some(&None) {
            lanes.pop();
            lane_color.pop();
            dashed_lanes.pop();
        }

        let used = row
            .segments
            .iter()
            .map(|s| s.from.max(s.to) as usize + 1)
            .max()
            .unwrap_or(1)
            .max(col + 1);
        max_lanes = max_lanes.max(used);
        rows.push(row);
    }

    (rows, max_lanes)
}
