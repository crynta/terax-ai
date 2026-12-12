use super::*;

fn layout(commits: &[(&str, &[&str])], state: &mut GraphState) -> Vec<GraphRow> {
    let parents: Vec<Vec<_>> = commits
        .iter()
        .map(|(_, parents)| parents.iter().map(|parent| parent.to_string()).collect())
        .collect();
    layout_graph(
        commits
            .iter()
            .zip(&parents)
            .map(|((sha, _), parents)| (*sha, parents.as_slice())),
        state,
    )
    .unwrap()
}

const MERGE_HISTORY: &[(&str, &[&str])] = &[
    ("E", &["D"]),
    ("D", &["C", "B"]),
    ("C", &["A"]),
    ("B", &["A"]),
    ("A", &[]),
];

#[test]
fn lane_colors_cycle_through_the_palette() {
    assert_eq!(lane_color(0), LANE_COLORS[0]);
    assert_eq!(lane_color(1), LANE_COLORS[1]);
    assert_eq!(lane_color(LANE_COLORS.len()), LANE_COLORS[0]);
}

#[test]
fn empty_log_has_no_rows_or_lanes() {
    let mut state = GraphState::default();
    assert!(layout(&[], &mut state).is_empty());
    assert!(state.lanes.is_empty());
}

#[test]
fn linear_history_stays_in_one_lane() {
    let rows = layout(
        &[("c", &["b"]), ("b", &["a"]), ("a", &[])],
        &mut GraphState::default(),
    );
    assert_eq!(
        rows.iter().map(|row| row.lane).collect::<Vec<_>>(),
        [0, 0, 0]
    );
    assert!(rows.iter().all(|row| row.lane_count == 1));
}

#[test]
fn colors_each_node_by_lane() {
    let rows = layout(MERGE_HISTORY, &mut GraphState::default());
    assert!(rows
        .iter()
        .all(|row| row.node_color == lane_color(row.lane as usize)));
}

#[test]
fn diverging_branch_uses_second_lane() {
    let rows = layout(MERGE_HISTORY, &mut GraphState::default());
    let lanes = rows
        .iter()
        .map(|row| (row.sha.as_str(), row.lane))
        .collect::<Vec<_>>();
    assert_eq!(lanes, [("E", 0), ("D", 0), ("C", 0), ("B", 1), ("A", 0)]);
    assert_eq!(
        rows.iter().map(|row| row.lane_count).collect::<Vec<_>>(),
        [1, 2, 2, 2, 2]
    );
}

#[test]
fn merge_commit_fans_out_a_branch_edge() {
    let rows = layout(&MERGE_HISTORY[1..], &mut GraphState::default());
    let merge_row = rows.iter().find(|row| row.sha == "D").unwrap();
    assert!(merge_row.bottom_edges.iter().any(|edge| matches!(
        edge,
        GraphEdge::Branch {
            from_lane: 0,
            to_lane: 1,
            ..
        }
    )));
}

#[test]
fn two_lanes_collapsing_create_a_merge_edge() {
    let rows = layout(&MERGE_HISTORY[1..], &mut GraphState::default());
    let root_row = rows.iter().find(|row| row.sha == "A").unwrap();
    assert!(root_row
        .top_edges
        .iter()
        .any(|edge| matches!(edge, GraphEdge::Merge { to_lane: 0, .. })));
}

#[test]
fn pagination_preserves_all_rows_and_graph_state() {
    let mut whole_state = GraphState::default();
    let whole = layout(MERGE_HISTORY, &mut whole_state);
    for split in 1..MERGE_HISTORY.len() {
        let mut state = GraphState::default();
        let mut paged = layout(&MERGE_HISTORY[..split], &mut state);
        paged.extend(layout(&MERGE_HISTORY[split..], &mut state));
        assert_eq!(paged, whole);
        assert_eq!(state, whole_state);
    }
}

#[test]
fn rail_uses_same_minimum_width_for_zero_and_one_lane() {
    assert_eq!(rail_width(0), rail_width(1));
}

#[test]
fn rail_grows_as_lanes_are_added() {
    assert!(rail_width(2) > rail_width(1));
    assert!(rail_width(3) > rail_width(2));
}

#[test]
fn rail_clamps_width_at_visible_lane_cap() {
    let capped = rail_width(MAX_VISIBLE_LANES);
    assert_eq!(rail_width(MAX_VISIBLE_LANES + 1), capped);
    assert_eq!(rail_width(100), capped);
}

#[test]
fn graph_cursor_rejects_excess_lanes_before_inspecting_shas() {
    let state = GraphState {
        lanes: vec![Some("pending".into()); MAX_GRAPH_LANES + 1],
        max_lane_count: (MAX_GRAPH_LANES + 1) as u32,
    };
    assert!(!state.is_valid(|_| panic!("excess lane count must fail before scanning")));
}

#[test]
fn graph_page_shortens_when_edges_fill_the_page_budget() {
    let mut state = GraphState {
        lanes: vec![Some("pending".into()); MAX_GRAPH_LANES - 1],
        max_lane_count: (MAX_GRAPH_LANES - 1) as u32,
    };
    let commits = vec![("new-root", &[][..]); 200];
    let first = layout_graph(commits.iter().copied(), &mut state).unwrap();
    assert!(!first.is_empty());
    assert!(first.len() < commits.len());
    let edges: usize = first
        .iter()
        .map(|row| row.top_edges.len() + row.bottom_edges.len())
        .sum();
    assert!(edges <= MAX_PAGE_EDGES);
    assert!(state.is_valid(|sha| sha == "pending"));

    let next = layout_graph(commits[first.len()..].iter().copied(), &mut state).unwrap();
    assert_eq!(next, first);
}

#[test]
fn graph_page_shortens_when_parent_search_fills_work_budget() {
    let parents = vec!["pending".to_owned(); MAX_GRAPH_LANES - 16];
    let commits = [
        ("a", parents.as_slice()),
        ("b", parents.as_slice()),
        ("c", parents.as_slice()),
    ];
    let mut state = GraphState::default();
    let first = layout_graph(commits, &mut state).unwrap();
    assert!(!first.is_empty());
    assert!(first.len() < commits.len());
    let second = layout_graph(commits[first.len()..].iter().copied(), &mut state).unwrap();
    assert_eq!(first.len() + second.len(), commits.len());
}

#[test]
fn graph_rejects_lane_and_parent_limit_violations() {
    let mut full = GraphState {
        lanes: vec![Some("pending".into()); MAX_GRAPH_LANES],
        max_lane_count: MAX_GRAPH_LANES as u32,
    };
    assert_eq!(
        layout_graph([("new-root", &[][..])], &mut full),
        Err(GraphLimit::Lanes)
    );
    let too_many_parents = vec!["pending".to_owned(); MAX_GRAPH_LANES + 1];
    assert_eq!(
        layout_graph(
            [("new-root", too_many_parents.as_slice())],
            &mut GraphState::default()
        ),
        Err(GraphLimit::Parents)
    );
}
