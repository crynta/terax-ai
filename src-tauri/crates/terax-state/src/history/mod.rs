use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use specta::Type;

pub use remote_web::{parse_remote_web_url, RemoteWebHost, RemoteWebInfo};
mod remote_web;

const MAX_VISIBLE_LANES: u32 = 6;
const LANE_WIDTH: u32 = 14;
const RAIL_PADDING: u32 = 22;

// The rail paints only six lanes. Allow a much wider graph for accurate
// continuation, but cap its IPC representation and the work per page.
const MAX_GRAPH_LANES: usize = 512;
const MAX_PAGE_EDGES: usize = 12_288;
const MAX_PAGE_LANE_VISITS: usize = 1_048_576;

pub fn rail_width(max_lane_count: u32) -> u32 {
    RAIL_PADDING + max_lane_count.min(MAX_VISIBLE_LANES).saturating_sub(1) * LANE_WIDTH
}

const LANE_COLORS: [&str; 8] = [
    "#60a5fa", "#c084fc", "#34d399", "#fbbf24", "#f472b6", "#22d3ee", "#fb923c", "#a3e635",
];

pub fn lane_color(lane: usize) -> &'static str {
    LANE_COLORS[lane % LANE_COLORS.len()]
}

#[derive(Debug, PartialEq, Eq, Serialize, Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum GraphEdge {
    Straight {
        lane: u32,
        color: &'static str,
    },
    Merge {
        from_lane: u32,
        to_lane: u32,
        color: &'static str,
    },
    Branch {
        from_lane: u32,
        to_lane: u32,
        color: &'static str,
    },
}

#[derive(Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct GraphRow {
    pub sha: String,
    pub lane: u32,
    pub node_color: &'static str,
    pub lane_count: u32,
    pub top_edges: Vec<GraphEdge>,
    pub bottom_edges: Vec<GraphEdge>,
}

/// Each lane holds the commit it expects next. Empty slots can be reused.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct GraphState {
    lanes: Vec<Option<String>>,
    max_lane_count: u32,
}

impl GraphState {
    pub fn rail_width(&self) -> u32 {
        rail_width(self.max_lane_count)
    }

    pub fn is_valid(&self, valid_sha: impl Fn(&str) -> bool) -> bool {
        self.max_lane_count as usize <= MAX_GRAPH_LANES
            && self.lanes.len() <= self.max_lane_count as usize
            && self.lanes.last().is_none_or(Option::is_some)
            && self.lanes.iter().flatten().all(|sha| valid_sha(sha))
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum GraphLimit {
    Lanes,
    Parents,
}

impl std::fmt::Display for GraphLimit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Lanes => write!(f, "Git history exceeds {MAX_GRAPH_LANES} graph lanes"),
            Self::Parents => write!(f, "Git commit exceeds {MAX_GRAPH_LANES} parents"),
        }
    }
}

fn first_free_slot(lanes: &mut Vec<Option<String>>) -> Result<usize, GraphLimit> {
    if let Some(index) = lanes.iter().position(Option::is_none) {
        return Ok(index);
    }
    if lanes.len() == MAX_GRAPH_LANES {
        return Err(GraphLimit::Lanes);
    }
    lanes.push(None);
    Ok(lanes.len() - 1)
}

fn straight(lane: usize) -> GraphEdge {
    GraphEdge::Straight {
        lane: lane as u32,
        color: lane_color(lane),
    }
}

/// Lay out the longest prefix that fits within one page's work and edge bounds.
pub fn layout_graph<'a>(
    commits: impl IntoIterator<Item = (&'a str, &'a [String])>,
    state: &mut GraphState,
) -> Result<Vec<GraphRow>, GraphLimit> {
    let lanes = &mut state.lanes;
    let mut rows = Vec::new();
    let mut visits_left = MAX_PAGE_LANE_VISITS;
    let mut edges_left = MAX_PAGE_EDGES;
    for (sha, parents) in commits {
        if parents.len() > MAX_GRAPH_LANES {
            return Err(GraphLimit::Parents);
        }
        // Bound the work before mutating the continuation. Each secondary
        // parent may scan the whole lane vector to find its lane and a free slot.
        let visits = 5 * (lanes.len() + parents.len() + 1)
            + 2 * MAX_GRAPH_LANES * parents.len().saturating_sub(1);
        let max_edges = 2 * (lanes.len() + parents.len()) + 1;
        if visits > visits_left || max_edges > edges_left {
            break;
        }
        visits_left -= visits;
        let lane = match lanes
            .iter()
            .position(|expected| expected.as_deref() == Some(sha))
        {
            Some(index) => index,
            None => first_free_slot(lanes)?,
        };
        let before = lanes.len();
        let mut top_edges = Vec::new();
        for (index, expected) in lanes.iter_mut().enumerate() {
            if expected.as_deref() == Some(sha) {
                *expected = None;
                if index != lane {
                    top_edges.push(GraphEdge::Merge {
                        from_lane: index as u32,
                        to_lane: lane as u32,
                        color: lane_color(index),
                    });
                    continue;
                }
                top_edges.push(straight(index));
            } else if expected.is_some() {
                top_edges.push(straight(index));
            }
        }

        let mut bottom_edges = Vec::new();
        let mut branch_targets = HashSet::new();
        if let Some((first, rest)) = parents.split_first() {
            lanes[lane] = Some(first.clone());
            for parent in rest {
                let target = match lanes
                    .iter()
                    .position(|expected| expected.as_ref() == Some(parent))
                {
                    Some(index) => index,
                    None => {
                        let free = first_free_slot(lanes)?;
                        lanes[free] = Some(parent.clone());
                        free
                    }
                };
                if target != lane {
                    branch_targets.insert(target);
                    bottom_edges.push(GraphEdge::Branch {
                        from_lane: lane as u32,
                        to_lane: target as u32,
                        color: lane_color(target),
                    });
                }
            }
        }
        for (index, expected) in lanes.iter().enumerate() {
            if expected.is_some() && !branch_targets.contains(&index) {
                bottom_edges.push(straight(index));
            }
        }
        while lanes.last().is_some_and(Option::is_none) {
            lanes.pop();
        }

        let lane_count = before.max(lanes.len()).max(lane + 1) as u32;
        state.max_lane_count = state.max_lane_count.max(lane_count);
        edges_left -= top_edges.len() + bottom_edges.len();
        rows.push(GraphRow {
            sha: sha.to_owned(),
            lane: lane as u32,
            node_color: lane_color(lane),
            lane_count,
            top_edges,
            bottom_edges,
        });
    }
    Ok(rows)
}

#[cfg(test)]
#[path = "tests/graph.rs"]
mod tests;
