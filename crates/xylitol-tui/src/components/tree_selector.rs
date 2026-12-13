use crate::keybindings::with_keybindings;
use crate::tui::{Component, InputEvent};
use crate::utils::{slice_by_column, truncate_to_width, visible_width};

const TREE_GUTTER_WIDTH: usize = 2;
const MIN_VISIBLE_ANCHOR_CONTENT_WIDTH: usize = 4;
const MAX_VISIBLE_ANCHOR_CONTENT_WIDTH: usize = 20;
const MIN_ANCHOR_CONTEXT_WIDTH: usize = 2;
const MAX_ANCHOR_CONTEXT_WIDTH: usize = 12;

struct HorizontalViewportRow {
    gutter: String,
    body: String,
    anchor_col: usize,
    body_width: usize,
    is_selected: bool,
}

fn render_horizontal_viewport(rows: &[HorizontalViewportRow], width: usize) -> Vec<String> {
    let viewport_width = width.saturating_sub(TREE_GUTTER_WIDTH);
    let max_body_width = rows.iter().map(|r| r.body_width).max().unwrap_or(0);
    let max_horizontal_scroll = max_body_width.saturating_sub(viewport_width);
    let selected = rows.iter().find(|r| r.is_selected);

    let mut horizontal_scroll = 0usize;
    if let Some(sel) = selected
        && max_horizontal_scroll > 0
    {
        let min_visible = MIN_VISIBLE_ANCHOR_CONTENT_WIDTH
            .max(viewport_width / 3)
            .min(MAX_VISIBLE_ANCHOR_CONTENT_WIDTH);
        if sel.anchor_col > viewport_width.saturating_sub(min_visible) {
            let anchor_context = MIN_ANCHOR_CONTEXT_WIDTH
                .max(viewport_width / 4)
                .min(MAX_ANCHOR_CONTEXT_WIDTH);
            horizontal_scroll =
                max_horizontal_scroll.min(sel.anchor_col.saturating_sub(anchor_context));
        }
    }

    rows.iter()
        .map(|row| {
            let body = if horizontal_scroll > 0 {
                slice_by_column(&row.body, horizontal_scroll, viewport_width)
            } else {
                row.body.clone()
            };
            let line = format!("{}{body}", row.gutter);
            truncate_to_width(&line, width, "", false)
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeNode {
    pub id: String,
    pub label: String,
    pub children: Vec<TreeNode>,
    pub annotation: Option<String>,
    pub annotation_at: Option<String>,
    pub kind: Option<String>,
}

impl TreeNode {
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            children: Vec::new(),
            annotation: None,
            annotation_at: None,
            kind: None,
        }
    }

    pub fn with_child(mut self, child: TreeNode) -> Self {
        self.children.push(child);
        self
    }

    pub fn with_children(mut self, children: impl IntoIterator<Item = TreeNode>) -> Self {
        self.children.extend(children);
        self
    }

    pub fn with_annotation(mut self, annotation: impl Into<String>) -> Self {
        self.annotation = Some(annotation.into());
        self
    }

    pub fn with_annotation_at(mut self, at: impl Into<String>) -> Self {
        self.annotation_at = Some(at.into());
        self
    }

    pub fn with_kind(mut self, kind: impl Into<String>) -> Self {
        self.kind = Some(kind.into());
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GutterInfo {
    pub position: usize,
    pub show: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlatNode {
    pub id: String,
    pub label: String,
    pub indent: usize,
    pub show_connector: bool,
    pub is_last: bool,
    pub gutters: Vec<GutterInfo>,
    pub is_virtual_root_child: bool,
    pub parent_id: Option<String>,
}

pub type TreeNodePredicate = Box<dyn Fn(&TreeNode) -> bool>;

pub type TreeLabelEditCallback = Box<dyn FnMut(String, Option<String>)>;

pub struct TreeSelectorTheme {
    pub cursor: Box<dyn Fn(&str) -> String>,
    pub prefix: Box<dyn Fn(&str) -> String>,
    pub label: Box<dyn Fn(&str) -> String>,
    pub selected_row: Box<dyn Fn(&str) -> String>,
    pub active_marker: Box<dyn Fn(&str) -> String>,
    pub scroll_info: Box<dyn Fn(&str) -> String>,
    pub empty: Box<dyn Fn(&str) -> String>,
    pub annotation: Box<dyn Fn(&str) -> String>,
    pub annotation_time: Box<dyn Fn(&str) -> String>,
    pub kind_prefix: Box<dyn Fn(&str) -> String>,
}

impl Default for TreeSelectorTheme {
    fn default() -> Self {
        Self {
            cursor: Box::new(|s| format!("\x1b[36m{s}\x1b[39m")),
            prefix: Box::new(|s| format!("\x1b[2m{s}\x1b[22m")),
            label: Box::new(|s| s.to_string()),
            selected_row: Box::new(|s| format!("\x1b[7m{s}\x1b[27m")),
            active_marker: Box::new(|s| format!("\x1b[36m{s}\x1b[39m")),
            scroll_info: Box::new(|s| format!("\x1b[2m{s}\x1b[22m")),
            empty: Box::new(|s| format!("\x1b[2m{s}\x1b[22m")),
            annotation: Box::new(|s| format!("\x1b[33m{s}\x1b[39m")),
            annotation_time: Box::new(|s| format!("\x1b[2m{s}\x1b[22m")),
            kind_prefix: Box::new(|kind| match kind {
                "user" => "\x1b[35muser: \x1b[39m".to_string(),
                "assistant" => "\x1b[32massistant: \x1b[39m".to_string(),
                "tool" => "\x1b[2mtool: \x1b[22m".to_string(),
                other => format!("\x1b[2m[{other}]: \x1b[22m"),
            }),
        }
    }
}

pub struct TreeSelectorOptions {
    pub max_visible: usize,
    pub unicode_connectors: bool,
    pub include_node: Option<TreeNodePredicate>,
    pub active_id: Option<String>,
    pub status_suffix: Option<String>,
}

impl Default for TreeSelectorOptions {
    fn default() -> Self {
        Self {
            max_visible: 12,
            unicode_connectors: true,
            include_node: None,
            active_id: None,
            status_suffix: None,
        }
    }
}

pub struct TreeSelector {
    roots: Vec<TreeNode>,
    flat: Vec<FlatNode>,
    filtered: Vec<FlatNode>,
    selected_index: usize,
    multiple_roots: bool,
    active_path_ids: std::collections::HashSet<String>,
    folded_nodes: std::collections::HashSet<String>,
    visible_children: std::collections::HashMap<String, Vec<String>>,
    visible_parent: std::collections::HashMap<String, Option<String>>,
    theme: TreeSelectorTheme,
    options: TreeSelectorOptions,
    search_query: String,
    show_annotation_timestamps: bool,
    origin: (u16, u16),
    visible_start: usize,
    visible_len: usize,
    rendered: bool,
    pub on_select: Option<Box<dyn FnMut(String)>>,
    pub on_cancel: Option<Box<dyn FnMut()>>,
    #[allow(clippy::type_complexity)]
    pub on_label_edit: Option<TreeLabelEditCallback>,
}

impl TreeSelector {
    pub fn new(
        roots: Vec<TreeNode>,
        theme: TreeSelectorTheme,
        options: TreeSelectorOptions,
    ) -> Self {
        let mut sel = Self {
            roots,
            flat: Vec::new(),
            filtered: Vec::new(),
            selected_index: 0,
            multiple_roots: false,
            active_path_ids: std::collections::HashSet::new(),
            folded_nodes: std::collections::HashSet::new(),
            visible_children: std::collections::HashMap::new(),
            visible_parent: std::collections::HashMap::new(),
            theme,
            options,
            search_query: String::new(),
            show_annotation_timestamps: false,
            origin: (0, 0),
            visible_start: 0,
            visible_len: 0,
            rendered: false,
            on_select: None,
            on_cancel: None,
            on_label_edit: None,
        };
        sel.rebuild();
        sel
    }

    pub fn set_annotation(&mut self, id: &str, annotation: Option<String>) {
        if let Some(node) = find_node_mut(&mut self.roots, id) {
            node.annotation = annotation;
        }
    }

    pub fn set_annotation_at(&mut self, id: &str, at: Option<String>) {
        if let Some(node) = find_node_mut(&mut self.roots, id) {
            node.annotation_at = at;
        }
    }

    pub fn annotation_of(&self, id: &str) -> Option<&str> {
        find_node(&self.roots, id).and_then(|n| n.annotation.as_deref())
    }

    pub fn select_id(&mut self, id: &str) -> bool {
        if let Some(idx) = self.filtered.iter().position(|n| n.id == id) {
            self.selected_index = idx;
            true
        } else {
            false
        }
    }

    pub fn set_include_node(&mut self, pred: Option<TreeNodePredicate>) {
        let prev_id = self.selected_id().map(str::to_string);
        self.options.include_node = pred;
        self.folded_nodes.clear();
        self.apply_filter();
        self.restore_selection(prev_id.as_deref());
    }

    pub fn set_status_suffix(&mut self, suffix: Option<String>) {
        self.options.status_suffix = suffix;
    }

    pub fn set_max_visible(&mut self, max_visible: usize) {
        self.options.max_visible = max_visible.max(1);
    }

    pub fn search_query(&self) -> &str {
        &self.search_query
    }

    pub fn set_search_query(&mut self, query: impl Into<String>) {
        let prev_id = self.selected_id().map(str::to_string);
        self.search_query = query.into();
        self.folded_nodes.clear();
        self.apply_filter();
        self.restore_selection(prev_id.as_deref());
    }

    pub fn clear_search_if_any(&mut self) -> bool {
        if self.search_query.is_empty() {
            return false;
        }
        let prev_id = self.selected_id().map(str::to_string);
        self.search_query.clear();
        self.folded_nodes.clear();
        self.apply_filter();
        self.restore_selection(prev_id.as_deref());
        true
    }

    pub fn show_annotation_timestamps(&self) -> bool {
        self.show_annotation_timestamps
    }

    pub fn set_show_annotation_timestamps(&mut self, show: bool) {
        self.show_annotation_timestamps = show;
    }

    pub fn toggle_annotation_timestamps(&mut self) {
        self.show_annotation_timestamps = !self.show_annotation_timestamps;
    }

    pub fn is_folded(&self, id: &str) -> bool {
        self.folded_nodes.contains(id)
    }

    pub fn selected_id(&self) -> Option<&str> {
        self.filtered
            .get(self.selected_index)
            .map(|n| n.id.as_str())
    }

    pub fn filtered_ids(&self) -> Vec<&str> {
        self.filtered.iter().map(|n| n.id.as_str()).collect()
    }

    pub fn filtered_nodes(&self) -> &[FlatNode] {
        &self.filtered
    }

    pub fn set_screen_origin(&mut self, col: u16, row: u16) {
        self.origin = (col, row);
    }

    pub fn item_index_at_screen_row(&self, row: u16) -> Option<usize> {
        if !self.rendered || row < self.origin.1 {
            return None;
        }
        let offset = (row - self.origin.1) as usize;
        if offset >= self.visible_len {
            return None;
        }
        let index = self.visible_start + offset;
        (index < self.filtered.len()).then_some(index)
    }

    fn restore_selection(&mut self, prev_id: Option<&str>) {
        if self.filtered.is_empty() {
            self.selected_index = 0;
            return;
        }
        if let Some(id) = prev_id
            && let Some(idx) = self.filtered.iter().position(|n| n.id == id)
        {
            self.selected_index = idx;
            return;
        }
        self.selected_index = 0;
    }

    fn refilter_preserving_selection(&mut self) {
        let prev_id = self.selected_id().map(str::to_string);
        self.apply_filter();
        self.restore_selection(prev_id.as_deref());
    }

    fn rebuild(&mut self) {
        let prev_id = self.selected_id().map(str::to_string);
        self.multiple_roots = self.roots.len() > 1;
        self.flat = flatten_tree(&self.roots, self.options.active_id.as_deref());
        self.build_active_path();
        self.apply_filter();
        if let Some(active) = self.options.active_id.as_deref() {
            self.selected_index = find_nearest_visible_index(&self.flat, &self.filtered, active);
        } else {
            self.restore_selection(prev_id.as_deref());
        }
    }

    fn build_active_path(&mut self) {
        self.active_path_ids.clear();
        let Some(leaf) = self.options.active_id.as_deref() else {
            return;
        };
        let by_id: std::collections::HashMap<&str, &FlatNode> =
            self.flat.iter().map(|n| (n.id.as_str(), n)).collect();
        let mut cur = Some(leaf);
        while let Some(id) = cur {
            self.active_path_ids.insert(id.to_string());
            cur = by_id.get(id).and_then(|n| n.parent_id.as_deref());
        }
    }

    fn apply_filter(&mut self) {
        let tokens: Vec<String> = self
            .search_query
            .to_lowercase()
            .split_whitespace()
            .filter(|t| !t.is_empty())
            .map(str::to_string)
            .collect();
        let mut filtered: Vec<FlatNode> = self
            .flat
            .iter()
            .filter(|flat| {
                if let Some(ref pred) = self.options.include_node
                    && !find_node(&self.roots, &flat.id).is_some_and(pred)
                {
                    return false;
                }
                if tokens.is_empty() {
                    return true;
                }
                let Some(node) = find_node(&self.roots, &flat.id) else {
                    return false;
                };
                let hay = format!(
                    "{} {} {} {}",
                    flat.label,
                    node.kind.as_deref().unwrap_or(""),
                    node.annotation.as_deref().unwrap_or(""),
                    node.annotation_at.as_deref().unwrap_or("")
                )
                .to_lowercase();
                tokens.iter().all(|t| hay.contains(t))
            })
            .cloned()
            .collect();

        if !self.folded_nodes.is_empty() {
            let mut skip = std::collections::HashSet::new();
            for flat in &filtered {
                if let Some(ref parent) = flat.parent_id
                    && (self.folded_nodes.contains(parent) || skip.contains(parent))
                {
                    skip.insert(flat.id.clone());
                }
            }
            filtered.retain(|n| !skip.contains(&n.id));
        }

        self.filtered = filtered;
        recalculate_visual_structure(&mut self.filtered, &self.flat);
        self.rebuild_visible_maps();
        let visible_roots = self
            .filtered
            .iter()
            .filter(|n| {
                n.parent_id
                    .as_ref()
                    .is_none_or(|p| !self.filtered.iter().any(|o| &o.id == p))
            })
            .count();
        self.multiple_roots = visible_roots > 1;
    }

    fn rebuild_visible_maps(&mut self) {
        self.visible_children.clear();
        self.visible_parent.clear();
        let visible: std::collections::HashSet<&str> =
            self.filtered.iter().map(|n| n.id.as_str()).collect();
        for flat in &self.filtered {
            let parent = flat
                .parent_id
                .clone()
                .filter(|p| visible.contains(p.as_str()));
            self.visible_parent.insert(flat.id.clone(), parent.clone());
            if let Some(p) = parent {
                self.visible_children
                    .entry(p)
                    .or_default()
                    .push(flat.id.clone());
            }
        }
    }

    fn is_foldable(&self, entry_id: &str) -> bool {
        let children = self.visible_children.get(entry_id);
        if children.map(|c| c.is_empty()).unwrap_or(true) {
            return false;
        }
        match self.visible_parent.get(entry_id) {
            None | Some(None) => true,
            Some(Some(parent)) => self
                .visible_children
                .get(parent)
                .is_some_and(|sibs| sibs.len() > 1),
        }
    }

    fn find_branch_segment_start(&self, direction: &str) -> usize {
        let Some(selected_id) = self.selected_id().map(str::to_string) else {
            return self.selected_index;
        };
        let index_by: std::collections::HashMap<&str, usize> = self
            .filtered
            .iter()
            .enumerate()
            .map(|(i, n)| (n.id.as_str(), i))
            .collect();
        let mut current_id = selected_id;
        if direction == "down" {
            loop {
                let children = self
                    .visible_children
                    .get(&current_id)
                    .cloned()
                    .unwrap_or_default();
                if children.is_empty() {
                    return *index_by
                        .get(current_id.as_str())
                        .unwrap_or(&self.selected_index);
                }
                if children.len() > 1 {
                    return *index_by
                        .get(children[0].as_str())
                        .unwrap_or(&self.selected_index);
                }
                current_id = children[0].clone();
            }
        }
        loop {
            let parent_id = self.visible_parent.get(&current_id).cloned().flatten();
            let Some(parent_id) = parent_id else {
                return *index_by
                    .get(current_id.as_str())
                    .unwrap_or(&self.selected_index);
            };
            let children = self
                .visible_children
                .get(&parent_id)
                .cloned()
                .unwrap_or_default();
            if children.len() > 1 {
                let segment_start = *index_by
                    .get(current_id.as_str())
                    .unwrap_or(&self.selected_index);
                if segment_start < self.selected_index {
                    return segment_start;
                }
            }
            current_id = parent_id;
        }
    }

    fn render_prefix(&self, flat: &FlatNode) -> String {
        let display_indent = if self.multiple_roots {
            flat.indent.saturating_sub(1)
        } else {
            flat.indent
        };
        let (branch_mid, branch_last, pipe) = if self.options.unicode_connectors {
            ("├", "└", "│")
        } else {
            ("|", "`", "|")
        };
        let connector = flat.show_connector && !flat.is_virtual_root_child;
        let connector_position = if connector {
            display_indent.saturating_sub(1)
        } else {
            usize::MAX
        };
        let is_folded = self.folded_nodes.contains(&flat.id);
        let foldable = self.is_foldable(&flat.id);
        let total_chars = display_indent.saturating_mul(3);
        let mut prefix_chars = Vec::with_capacity(total_chars);
        for i in 0..total_chars {
            let level = i / 3;
            let pos_in_level = i % 3;
            if let Some(gutter) = flat.gutters.iter().find(|g| g.position == level) {
                if pos_in_level == 0 {
                    prefix_chars.push(if gutter.show { pipe } else { " " });
                } else {
                    prefix_chars.push(" ");
                }
            } else if connector && level == connector_position {
                match pos_in_level {
                    0 => prefix_chars.push(if flat.is_last {
                        branch_last
                    } else {
                        branch_mid
                    }),
                    1 => prefix_chars.push(if is_folded {
                        "⊞"
                    } else if foldable {
                        "⊟"
                    } else {
                        "─"
                    }),
                    _ => prefix_chars.push(" "),
                }
            } else {
                prefix_chars.push(" ");
            }
        }
        prefix_chars.concat()
    }

    fn display_label_parts(&self, flat: &FlatNode) -> String {
        let node = find_node(&self.roots, &flat.id);
        let mut out = String::new();
        if let Some(ann) = node.and_then(|n| n.annotation.as_deref()) {
            out.push_str(&(self.theme.annotation)(&format!("[{ann}] ")));
            if self.show_annotation_timestamps
                && let Some(at) = node.and_then(|n| n.annotation_at.as_deref())
            {
                out.push_str(&(self.theme.annotation_time)(&format!("{at} ")));
            }
        }
        if let Some(kind) = node.and_then(|n| n.kind.as_deref()) {
            out.push_str(&(self.theme.kind_prefix)(kind));
        }
        out.push_str(&(self.theme.label)(&flat.label));
        out
    }
}

type FlattenStackItem<'a> = (
    &'a TreeNode,
    usize,
    bool,
    bool,
    bool,
    Vec<GutterInfo>,
    bool,
    Option<String>,
);

type RecalcStackItem = (String, usize, bool, bool, bool, Vec<GutterInfo>, bool);

fn child_indent_for(indent: usize, multiple_children: bool, just_branched: bool) -> usize {
    if multiple_children || (just_branched && indent > 0) {
        indent + 1
    } else {
        indent
    }
}

pub fn flatten_tree(roots: &[TreeNode], active_id: Option<&str>) -> Vec<FlatNode> {
    let mut result = Vec::new();
    let contains_active = mark_contains_active(roots, active_id);

    let multiple_roots = roots.len() > 1;
    let mut ordered_roots: Vec<&TreeNode> = roots.iter().collect();
    ordered_roots.sort_by_key(|n| !contains_active.contains(n.id.as_str()));

    let mut stack: Vec<FlattenStackItem<'_>> = Vec::new();

    for (i, root) in ordered_roots.iter().rev().enumerate() {
        let is_last = i == 0;
        stack.push((
            root,
            if multiple_roots { 1 } else { 0 },
            multiple_roots,
            multiple_roots,
            is_last,
            Vec::new(),
            multiple_roots,
            None,
        ));
    }

    while let Some((
        node,
        indent,
        just_branched,
        show_connector,
        is_last,
        gutters,
        is_virtual,
        parent_id,
    )) = stack.pop()
    {
        result.push(FlatNode {
            id: node.id.clone(),
            label: node.label.clone(),
            indent,
            show_connector,
            is_last,
            gutters: gutters.clone(),
            is_virtual_root_child: is_virtual,
            parent_id,
        });

        let multiple_children = node.children.len() > 1;
        let mut ordered_children: Vec<&TreeNode> = node.children.iter().collect();
        ordered_children.sort_by_key(|n| !contains_active.contains(n.id.as_str()));

        let child_indent = child_indent_for(indent, multiple_children, just_branched);

        let connector_displayed = show_connector && !is_virtual;
        let current_display_indent = if multiple_roots {
            indent.saturating_sub(1)
        } else {
            indent
        };
        let connector_position = current_display_indent.saturating_sub(1);
        let child_gutters: Vec<GutterInfo> = if connector_displayed {
            let mut g = gutters;
            g.push(GutterInfo {
                position: connector_position,
                show: !is_last,
            });
            g
        } else {
            gutters
        };

        for (i, child) in ordered_children.iter().rev().enumerate() {
            let child_is_last = i == 0;
            stack.push((
                child,
                child_indent,
                multiple_children,
                multiple_children,
                child_is_last,
                child_gutters.clone(),
                false,
                Some(node.id.clone()),
            ));
        }
    }

    result
}

fn mark_contains_active(
    roots: &[TreeNode],
    active_id: Option<&str>,
) -> std::collections::HashSet<String> {
    let mut set = std::collections::HashSet::new();
    let Some(active) = active_id else {
        return set;
    };
    fn walk(node: &TreeNode, active: &str, set: &mut std::collections::HashSet<String>) -> bool {
        let mut has = node.id == active;
        for child in &node.children {
            if walk(child, active, set) {
                has = true;
            }
        }
        if has {
            set.insert(node.id.clone());
        }
        has
    }
    for root in roots {
        walk(root, active, &mut set);
    }
    set
}

fn find_node<'a>(roots: &'a [TreeNode], id: &str) -> Option<&'a TreeNode> {
    for root in roots {
        if root.id == id {
            return Some(root);
        }
        if let Some(n) = find_node(&root.children, id) {
            return Some(n);
        }
    }
    None
}

fn find_node_mut<'a>(roots: &'a mut [TreeNode], id: &str) -> Option<&'a mut TreeNode> {
    for root in roots {
        if root.id == id {
            return Some(root);
        }
        if let Some(n) = find_node_mut(&mut root.children, id) {
            return Some(n);
        }
    }
    None
}

fn find_nearest_visible_index(flat: &[FlatNode], filtered: &[FlatNode], target: &str) -> usize {
    if filtered.is_empty() {
        return 0;
    }
    let visible: std::collections::HashMap<&str, usize> = filtered
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id.as_str(), i))
        .collect();
    let by_id: std::collections::HashMap<&str, &FlatNode> =
        flat.iter().map(|n| (n.id.as_str(), n)).collect();
    let mut cur = Some(target);
    while let Some(id) = cur {
        if let Some(&idx) = visible.get(id) {
            return idx;
        }
        cur = by_id.get(id).and_then(|n| n.parent_id.as_deref());
    }
    filtered.len() - 1
}

fn recalculate_visual_structure(filtered: &mut [FlatNode], flat: &[FlatNode]) {
    if filtered.is_empty() {
        return;
    }
    let visible_ids: std::collections::HashSet<&str> =
        filtered.iter().map(|n| n.id.as_str()).collect();
    let entry_map: std::collections::HashMap<&str, &FlatNode> =
        flat.iter().map(|n| (n.id.as_str(), n)).collect();

    let find_visible_ancestor = |node_id: &str| -> Option<String> {
        let mut current = entry_map.get(node_id).and_then(|n| n.parent_id.clone());
        while let Some(id) = current {
            if visible_ids.contains(id.as_str()) {
                return Some(id);
            }
            current = entry_map.get(id.as_str()).and_then(|n| n.parent_id.clone());
        }
        None
    };

    let mut visible_parent: std::collections::HashMap<String, Option<String>> =
        std::collections::HashMap::new();
    let mut visible_children: std::collections::HashMap<Option<String>, Vec<String>> =
        std::collections::HashMap::new();
    visible_children.insert(None, Vec::new());

    for node in filtered.iter() {
        let ancestor = find_visible_ancestor(&node.id);
        visible_parent.insert(node.id.clone(), ancestor.clone());
        visible_children
            .entry(ancestor)
            .or_default()
            .push(node.id.clone());
    }

    let visible_root_ids = visible_children.get(&None).cloned().unwrap_or_default();
    let multiple_roots = visible_root_ids.len() > 1;

    let filtered_map: std::collections::HashMap<String, usize> = filtered
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id.clone(), i))
        .collect();

    let mut stack: Vec<RecalcStackItem> = Vec::new();
    for (i, id) in visible_root_ids.iter().rev().enumerate() {
        let is_last = i == 0;
        stack.push((
            id.clone(),
            if multiple_roots { 1 } else { 0 },
            multiple_roots,
            multiple_roots,
            is_last,
            Vec::new(),
            multiple_roots,
        ));
    }

    while let Some((node_id, indent, just_branched, show_connector, is_last, gutters, is_virtual)) =
        stack.pop()
    {
        let Some(&idx) = filtered_map.get(&node_id) else {
            continue;
        };
        {
            let flat_node = &mut filtered[idx];
            flat_node.indent = indent;
            flat_node.show_connector = show_connector;
            flat_node.is_last = is_last;
            flat_node.gutters = gutters.clone();
            flat_node.is_virtual_root_child = is_virtual;
        }

        let children = visible_children
            .get(&Some(node_id.clone()))
            .cloned()
            .unwrap_or_default();
        let multiple_children = children.len() > 1;
        let child_indent = child_indent_for(indent, multiple_children, just_branched);
        let connector_displayed = show_connector && !is_virtual;
        let current_display_indent = if multiple_roots {
            indent.saturating_sub(1)
        } else {
            indent
        };
        let connector_position = current_display_indent.saturating_sub(1);
        let child_gutters = if connector_displayed {
            let mut g = gutters;
            g.push(GutterInfo {
                position: connector_position,
                show: !is_last,
            });
            g
        } else {
            gutters
        };

        for (i, child_id) in children.iter().rev().enumerate() {
            let child_is_last = i == 0;
            stack.push((
                child_id.clone(),
                child_indent,
                multiple_children,
                multiple_children,
                child_is_last,
                child_gutters.clone(),
                false,
            ));
        }
    }
}

impl Component for TreeSelector {
    fn render(&mut self, width: usize) -> Vec<String> {
        let mut lines = Vec::new();
        self.rendered = true;
        self.visible_start = 0;
        self.visible_len = 0;
        if self.filtered.is_empty() {
            lines.push(truncate_to_width(
                &(self.theme.empty)("  No entries found"),
                width,
                "",
                false,
            ));
            let mut scroll = "  (0/0)".to_string();
            if let Some(ref suffix) = self.options.status_suffix {
                scroll.push(' ');
                scroll.push_str(suffix);
            }
            lines.push(truncate_to_width(
                &(self.theme.scroll_info)(&scroll),
                width,
                "",
                false,
            ));
            return lines;
        }

        let max_visible = self.options.max_visible.max(1);
        let start = self
            .selected_index
            .saturating_sub(max_visible / 2)
            .min(self.filtered.len().saturating_sub(max_visible));
        let end = (start + max_visible).min(self.filtered.len());
        self.visible_start = start;
        self.visible_len = end.saturating_sub(start);

        let mut rows = Vec::with_capacity(end - start);
        for i in start..end {
            let flat = &self.filtered[i];
            let is_selected = i == self.selected_index;
            let gutter = if is_selected {
                (self.theme.cursor)("› ")
            } else {
                "  ".to_string()
            };
            let prefix = (self.theme.prefix)(&self.render_prefix(flat));
            let shows_fold_in_connector = flat.show_connector && !flat.is_virtual_root_child;
            let fold_marker = if self.folded_nodes.contains(&flat.id) && !shows_fold_in_connector {
                (self.theme.active_marker)("⊞ ")
            } else {
                String::new()
            };
            let marker = if self.active_path_ids.contains(&flat.id) {
                (self.theme.active_marker)("• ")
            } else {
                String::new()
            };
            let label = self.display_label_parts(flat);
            let prefix_part = format!("{prefix}{fold_marker}{marker}");
            let anchor_col = visible_width(&prefix_part);
            let mut body = format!("{prefix_part}{label}");
            let mut gutter_out = gutter;
            if is_selected {
                gutter_out = (self.theme.selected_row)(&gutter_out);
                body = (self.theme.selected_row)(&body);
            }
            let body_width = visible_width(&body);
            rows.push(HorizontalViewportRow {
                gutter: gutter_out,
                body,
                anchor_col,
                body_width,
                is_selected,
            });
        }
        lines.extend(render_horizontal_viewport(&rows, width));

        let mut scroll = format!("  ({}/{})", self.selected_index + 1, self.filtered.len());
        if let Some(ref suffix) = self.options.status_suffix {
            scroll.push(' ');
            scroll.push_str(suffix);
        }
        lines.push(truncate_to_width(
            &(self.theme.scroll_info)(&scroll),
            width,
            "",
            false,
        ));
        lines
    }

    // @llmanspec:req:r1677#导航搜索与折叠流转
    fn handle_input(&mut self, event: InputEvent) {
        let InputEvent::Key(ref key) = event else {
            return;
        };
        let up = with_keybindings(|kb| kb.matches_event(key, "tui.select.up"));
        let down = with_keybindings(|kb| kb.matches_event(key, "tui.select.down"));
        let page_up = with_keybindings(|kb| kb.matches_event(key, "tui.select.pageUp"));
        let page_down = with_keybindings(|kb| kb.matches_event(key, "tui.select.pageDown"));
        let confirm = with_keybindings(|kb| kb.matches_event(key, "tui.select.confirm"));
        let cancel = with_keybindings(|kb| kb.matches_event(key, "tui.select.cancel"));
        let backspace = crate::keys::matches_key_event(key, "backspace");

        if cancel {
            if self.clear_search_if_any() {
                return;
            }
            if let Some(ref mut cb) = self.on_cancel {
                cb();
            }
            return;
        }

        if backspace {
            if !self.search_query.is_empty() {
                self.search_query.pop();
                self.folded_nodes.clear();
                self.refilter_preserving_selection();
            }
            return;
        }

        let fold_up = with_keybindings(|kb| kb.matches_event(key, "tui.tree.foldOrUp"));
        let unfold_down = with_keybindings(|kb| kb.matches_event(key, "tui.tree.unfoldOrDown"));
        let edit_label = with_keybindings(|kb| kb.matches_event(key, "tui.tree.editLabel"));
        let toggle_ts =
            with_keybindings(|kb| kb.matches_event(key, "tui.tree.toggleLabelTimestamp"));

        if fold_up {
            let id = self.selected_id().map(str::to_string);
            if let Some(ref id) = id
                && self.is_foldable(id)
                && !self.folded_nodes.contains(id)
            {
                self.folded_nodes.insert(id.clone());
                self.refilter_preserving_selection();
            } else {
                self.selected_index = self.find_branch_segment_start("up");
            }
            return;
        }
        if unfold_down {
            let id = self.selected_id().map(str::to_string);
            if let Some(ref id) = id
                && self.folded_nodes.contains(id)
            {
                self.folded_nodes.remove(id);
                self.refilter_preserving_selection();
            } else {
                self.selected_index = self.find_branch_segment_start("down");
            }
            return;
        }
        if edit_label {
            if let Some(id) = self.selected_id().map(str::to_string) {
                let current = find_node(&self.roots, &id).and_then(|n| n.annotation.clone());
                if let Some(ref mut cb) = self.on_label_edit {
                    cb(id, current);
                }
            }
            return;
        }
        if toggle_ts {
            self.toggle_annotation_timestamps();
            return;
        }

        if let Some(ch) = crate::keys::printable_from_key_event(key) {
            if ch == " " && self.search_query.is_empty() {
                return;
            }
            self.search_query.push_str(&ch);
            self.folded_nodes.clear();
            self.refilter_preserving_selection();
            return;
        }

        let len = self.filtered.len();
        if len == 0 {
            return;
        }

        if up {
            self.selected_index = if self.selected_index == 0 {
                len - 1
            } else {
                self.selected_index - 1
            };
        } else if down {
            self.selected_index = if self.selected_index + 1 >= len {
                0
            } else {
                self.selected_index + 1
            };
        } else if page_up {
            self.selected_index = self
                .selected_index
                .saturating_sub(self.options.max_visible.max(1));
        } else if page_down {
            self.selected_index =
                (self.selected_index + self.options.max_visible.max(1)).min(len - 1);
        } else if confirm
            && let Some(id) = self.selected_id().map(str::to_string)
            && let Some(ref mut cb) = self.on_select
        {
            cb(id);
        }
    }

    fn invalidate(&mut self) {
        self.rendered = false;
        self.visible_start = 0;
        self.visible_len = 0;
    }

    fn set_screen_origin(&mut self, col: u16, row: u16) {
        TreeSelector::set_screen_origin(self, col, row);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_branch() -> Vec<TreeNode> {
        vec![
            TreeNode::new("r", "root").with_children([
                TreeNode::new("a", "A").with_child(TreeNode::new("a1", "A1")),
                TreeNode::new("b", "B")
                    .with_children([TreeNode::new("b1", "B1"), TreeNode::new("b2", "B2")]),
            ]),
        ]
    }

    #[test]
    fn screen_row_maps_to_filtered_index_through_origin_and_scroll() {
        let roots =
            vec![TreeNode::new("r", "root").with_children(
                (0..20).map(|i| TreeNode::new(format!("n{i}"), format!("node-{i}"))),
            )];
        let mut sel = TreeSelector::new(
            roots,
            TreeSelectorTheme::default(),
            TreeSelectorOptions {
                max_visible: 4,
                ..TreeSelectorOptions::default()
            },
        );
        sel.set_screen_origin(1, 5);
        assert!(sel.select_id("n10"));
        let _ = sel.render(60);
        assert_eq!(sel.item_index_at_screen_row(5), Some(9));
        assert_eq!(sel.item_index_at_screen_row(7), Some(11));
        assert_eq!(
            sel.item_index_at_screen_row(4),
            None,
            "row above the origin"
        );
        assert_eq!(
            sel.item_index_at_screen_row(9),
            None,
            "row past the visible window"
        );
    }

    #[test]
    fn screen_row_mapping_needs_render_and_survives_empty_filter() {
        let mut sel = TreeSelector::new(
            sample_branch(),
            TreeSelectorTheme::default(),
            TreeSelectorOptions::default(),
        );
        sel.set_screen_origin(0, 2);
        assert_eq!(sel.item_index_at_screen_row(2), None, "no window yet");
        let _ = sel.render(60);
        assert_eq!(sel.item_index_at_screen_row(2), Some(0));
        sel.set_search_query("zzz-no-match");
        let _ = sel.render(60);
        assert_eq!(
            sel.item_index_at_screen_row(2),
            None,
            "empty filter has no item rows"
        );
    }

    #[test]
    fn flatten_keeps_single_child_chain_flat_until_branch() {
        let flat = flatten_tree(&sample_branch(), Some("b2"));
        let by_id: std::collections::HashMap<_, _> =
            flat.iter().map(|n| (n.id.as_str(), n)).collect();
        assert_eq!(by_id["r"].indent, 0);
        assert_eq!(by_id["a"].indent, 1);
        assert!(by_id["a"].show_connector);
        assert_eq!(by_id["b"].indent, 1);
        assert!(by_id["a1"].indent >= by_id["a"].indent);
        assert_eq!(by_id["b1"].indent, by_id["b2"].indent);
        assert!(by_id["b1"].show_connector || by_id["b2"].show_connector);
    }

    #[test]
    fn filter_recalculates_sibling_indent() {
        let roots = sample_branch();
        let sel = TreeSelector::new(
            roots,
            TreeSelectorTheme::default(),
            TreeSelectorOptions {
                include_node: Some(Box::new(|n| n.id != "a" && n.id != "a1")),
                active_id: Some("b2".into()),
                ..TreeSelectorOptions::default()
            },
        );
        let ids = sel.filtered_ids();
        assert!(!ids.contains(&"a"));
        assert!(ids.contains(&"b1"));
        assert!(ids.contains(&"b2"));
        let b1 = sel.filtered_nodes().iter().find(|n| n.id == "b1").unwrap();
        let b2 = sel.filtered_nodes().iter().find(|n| n.id == "b2").unwrap();
        assert_eq!(b1.indent, b2.indent);
    }

    #[test]
    fn navigation_confirm_fires_on_select() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        use std::cell::RefCell;
        use std::rc::Rc;

        let picked = Rc::new(RefCell::new(None));
        let picked_cb = picked.clone();
        let mut sel = TreeSelector::new(
            sample_branch(),
            TreeSelectorTheme::default(),
            TreeSelectorOptions::default(),
        );
        sel.on_select = Some(Box::new(move |id| {
            *picked_cb.borrow_mut() = Some(id);
        }));
        sel.handle_input(InputEvent::Key(KeyEvent::new(
            KeyCode::Down,
            KeyModifiers::NONE,
        )));
        sel.handle_input(InputEvent::Key(KeyEvent::new(
            KeyCode::Enter,
            KeyModifiers::NONE,
        )));
        assert!(picked.borrow().is_some());
    }

    #[test]
    fn search_filters_labels_and_esc_clears() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

        let mut sel = TreeSelector::new(
            sample_branch(),
            TreeSelectorTheme::default(),
            TreeSelectorOptions::default(),
        );
        sel.handle_input(InputEvent::Key(KeyEvent::new(
            KeyCode::Char('b'),
            KeyModifiers::NONE,
        )));
        sel.handle_input(InputEvent::Key(KeyEvent::new(
            KeyCode::Char('1'),
            KeyModifiers::NONE,
        )));
        assert_eq!(sel.search_query(), "b1");
        let ids = sel.filtered_ids();
        assert!(ids.contains(&"b1"));
        assert!(!ids.contains(&"a1"));
        assert!(!ids.contains(&"b2"));
        sel.handle_input(InputEvent::Key(KeyEvent::new(
            KeyCode::Esc,
            KeyModifiers::NONE,
        )));
        assert!(sel.search_query().is_empty());
        assert!(sel.filtered_ids().contains(&"a1"));
    }

    #[test]
    fn page_bindings_empty_left_right_inert() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

        let roots =
            vec![TreeNode::new("r", "root").with_children(
                (0..20).map(|i| TreeNode::new(format!("n{i}"), format!("node-{i}"))),
            )];
        let mut sel = TreeSelector::new(
            roots,
            TreeSelectorTheme::default(),
            TreeSelectorOptions {
                max_visible: 5,
                ..TreeSelectorOptions::default()
            },
        );
        assert_eq!(sel.selected_index, 0);
        sel.handle_input(InputEvent::Key(KeyEvent::new(
            KeyCode::Right,
            KeyModifiers::NONE,
        )));
        assert_eq!(sel.selected_index, 0);
        sel.handle_input(InputEvent::Key(KeyEvent::new(
            KeyCode::Left,
            KeyModifiers::NONE,
        )));
        assert_eq!(sel.selected_index, 0);
    }

    #[test]
    fn page_up_down_move_by_max_visible_when_bound() {
        use crate::keybindings::{
            KeybindingsConfig, KeybindingsManager, KeybindingsScope, create_default_definitions,
        };
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        use std::cell::RefCell;
        use std::rc::Rc;

        let mut user = KeybindingsConfig::new();
        user.insert("tui.select.pageUp".into(), vec!["pageUp".into()]);
        user.insert("tui.select.pageDown".into(), vec!["pageDown".into()]);
        let kb = Rc::new(RefCell::new(KeybindingsManager::new(
            create_default_definitions(),
            user,
        )));
        let _scope = KeybindingsScope::enter(kb);

        let roots =
            vec![TreeNode::new("r", "root").with_children(
                (0..20).map(|i| TreeNode::new(format!("n{i}"), format!("node-{i}"))),
            )];
        let mut sel = TreeSelector::new(
            roots,
            TreeSelectorTheme::default(),
            TreeSelectorOptions {
                max_visible: 5,
                ..TreeSelectorOptions::default()
            },
        );
        assert_eq!(sel.selected_index, 0);
        sel.handle_input(InputEvent::Key(KeyEvent::new(
            KeyCode::PageDown,
            KeyModifiers::NONE,
        )));
        assert_eq!(sel.selected_index, 5);
        sel.handle_input(InputEvent::Key(KeyEvent::new(
            KeyCode::PageUp,
            KeyModifiers::NONE,
        )));
        assert_eq!(sel.selected_index, 0);
    }

    #[test]
    fn fold_hides_descendants_and_shows_marker() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

        let mut sel = TreeSelector::new(
            sample_branch(),
            TreeSelectorTheme::default(),
            TreeSelectorOptions::default(),
        );
        while sel.selected_id() != Some("b") {
            sel.handle_input(InputEvent::Key(KeyEvent::new(
                KeyCode::Down,
                KeyModifiers::NONE,
            )));
            if sel.selected_id() == Some("b") {
                break;
            }
            if sel.selected_index > 20 {
                break;
            }
        }
        assert_eq!(sel.selected_id(), Some("b"));
        sel.handle_input(InputEvent::Key(KeyEvent::new(
            KeyCode::Left,
            KeyModifiers::CONTROL,
        )));
        assert!(sel.is_folded("b"));
        let ids = sel.filtered_ids();
        assert!(!ids.contains(&"b1") && !ids.contains(&"b2"));
        let joined = sel.render(80).join("\n");
        assert!(
            joined.contains('⊞') || joined.contains("⊞"),
            "fold mark: {joined}"
        );
    }

    #[test]
    fn annotation_renders_and_edit_callback_fires() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        use std::cell::RefCell;
        use std::rc::Rc;

        let roots = vec![
            TreeNode::new("r", "root")
                .with_annotation("keep")
                .with_annotation_at("2d")
                .with_child(TreeNode::new("a", "A")),
        ];
        let edited = Rc::new(RefCell::new(None));
        let edited_cb = edited.clone();
        let mut sel = TreeSelector::new(
            roots,
            TreeSelectorTheme::default(),
            TreeSelectorOptions::default(),
        );
        sel.on_label_edit = Some(Box::new(move |id, ann| {
            *edited_cb.borrow_mut() = Some((id, ann));
        }));
        sel.set_show_annotation_timestamps(true);
        let text = sel.render(80).join("\n");
        assert!(text.contains("[keep]") && text.contains("2d") && text.contains("root"));

        sel.handle_input(InputEvent::Key(KeyEvent::new(
            KeyCode::Char('l'),
            KeyModifiers::SHIFT,
        )));
        assert_eq!(
            edited.borrow().clone(),
            Some(("r".into(), Some("keep".into())))
        );
    }

    #[test]
    fn kind_prefix_renders_before_label() {
        let roots = vec![TreeNode::new("u1", "hello body").with_kind("user")];
        let mut sel = TreeSelector::new(
            roots,
            TreeSelectorTheme::default(),
            TreeSelectorOptions::default(),
        );
        let text = sel.render(80).join("\n");
        assert!(
            text.contains("user:") && text.contains("hello body"),
            "kind prefix + plain label; got:\n{text}"
        );
        assert!(
            !text.contains("user: hello body"),
            "role must not be baked into a single unstyled blob when kind is set; got:\n{text}"
        );
    }

    #[test]
    fn no_kind_skips_forced_prefix() {
        let roots = vec![TreeNode::new("r", "plain-only")];
        let mut sel = TreeSelector::new(
            roots,
            TreeSelectorTheme::default(),
            TreeSelectorOptions::default(),
        );
        let text = sel.render(80).join("\n");
        assert!(text.contains("plain-only"));
        assert!(
            !text.contains("user:") && !text.contains("assistant:") && !text.contains("tool:"),
            "no kind → no forced role prefix; got:\n{text}"
        );
    }

    #[test]
    fn search_matches_kind() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

        let roots = vec![
            TreeNode::new("u", "hello").with_kind("user"),
            TreeNode::new("t", "rg -n").with_kind("tool"),
        ];
        let mut sel = TreeSelector::new(
            roots,
            TreeSelectorTheme::default(),
            TreeSelectorOptions::default(),
        );
        sel.handle_input(InputEvent::Key(KeyEvent::new(
            KeyCode::Char('t'),
            KeyModifiers::NONE,
        )));
        sel.handle_input(InputEvent::Key(KeyEvent::new(
            KeyCode::Char('o'),
            KeyModifiers::NONE,
        )));
        sel.handle_input(InputEvent::Key(KeyEvent::new(
            KeyCode::Char('o'),
            KeyModifiers::NONE,
        )));
        sel.handle_input(InputEvent::Key(KeyEvent::new(
            KeyCode::Char('l'),
            KeyModifiers::NONE,
        )));
        let text = sel.render(80).join("\n");
        assert!(
            text.contains("rg -n") || text.contains("tool:"),
            "search 'tool' should keep kind=tool node; got:\n{text}"
        );
        assert!(
            !text.contains("hello"),
            "user node should be filtered out; got:\n{text}"
        );
    }

    #[test]
    fn horizontal_pan_keeps_deep_selected_label_visible() {
        let deep = TreeNode::new("r", "root").with_child(TreeNode::new("a", "A").with_child(
            TreeNode::new("b", "B").with_child(TreeNode::new("c", "C").with_child(TreeNode::new(
                "leaf",
                "UNIQUE_TAIL_MARKER_xyz_should_remain_visible_when_selected",
            ))),
        ));
        let mut sel = TreeSelector::new(
            vec![deep],
            TreeSelectorTheme::default(),
            TreeSelectorOptions {
                active_id: Some("leaf".into()),
                max_visible: 8,
                ..TreeSelectorOptions::default()
            },
        );
        assert_eq!(sel.selected_id(), Some("leaf"));
        let narrow = sel.render(28).join("\n");
        assert!(
            narrow.contains("UNIQUE_TAIL")
                || narrow.contains("MARKER")
                || narrow.contains("visible"),
            "selected deep row should pan so label content remains; got:\n{narrow}"
        );
    }

    #[test]
    fn status_suffix_appears_in_render() {
        let mut sel = TreeSelector::new(
            sample_branch(),
            TreeSelectorTheme::default(),
            TreeSelectorOptions {
                status_suffix: Some("[no-tools]".into()),
                ..TreeSelectorOptions::default()
            },
        );
        let lines = sel.render(80);
        let joined = lines.join("\n");
        assert!(
            joined.contains("[no-tools]") && joined.contains("/"),
            "status suffix missing: {joined}"
        );
    }

    #[test]
    fn empty_filter_renders_no_match_hint() {
        let mut sel = TreeSelector::new(
            sample_branch(),
            TreeSelectorTheme::default(),
            TreeSelectorOptions::default(),
        );
        sel.set_search_query("zzz-no-match-xyz");
        assert!(sel.filtered_ids().is_empty());
        let joined = sel.render(80).join("\n");
        assert!(
            joined.contains("No entries found"),
            "empty visible list must show no_match/empty hint:\n{joined}"
        );
        assert!(
            joined.contains("(0/0)"),
            "empty status should report 0/0:\n{joined}"
        );
    }

    #[test]
    fn selection_keeps_id_when_still_visible_after_include_filter() {
        let mut sel = TreeSelector::new(
            sample_branch(),
            TreeSelectorTheme::default(),
            TreeSelectorOptions::default(),
        );
        while sel.selected_id() != Some("b1") {
            sel.handle_input(InputEvent::Key(crossterm::event::KeyEvent::new(
                crossterm::event::KeyCode::Down,
                crossterm::event::KeyModifiers::NONE,
            )));
            if sel.selected_index > 20 {
                break;
            }
        }
        assert_eq!(sel.selected_id(), Some("b1"));
        let before_index = sel.selected_index;
        sel.set_include_node(Some(Box::new(|n| n.id != "a" && n.id != "a1")));
        assert!(
            sel.filtered_ids().contains(&"b1"),
            "b1 should remain visible"
        );
        assert_eq!(
            sel.selected_id(),
            Some("b1"),
            "still-visible id must stay selected (was index {before_index}, now {})",
            sel.selected_index
        );
    }

    #[test]
    fn selection_falls_back_to_first_when_id_filtered_out() {
        let mut sel = TreeSelector::new(
            sample_branch(),
            TreeSelectorTheme::default(),
            TreeSelectorOptions::default(),
        );
        while sel.selected_id() != Some("a1") {
            sel.handle_input(InputEvent::Key(crossterm::event::KeyEvent::new(
                crossterm::event::KeyCode::Down,
                crossterm::event::KeyModifiers::NONE,
            )));
            if sel.selected_index > 20 {
                break;
            }
        }
        assert_eq!(sel.selected_id(), Some("a1"));
        sel.set_include_node(Some(Box::new(|n| n.id != "a" && n.id != "a1")));
        assert!(!sel.filtered_ids().contains(&"a1"));
        assert_eq!(
            sel.selected_index, 0,
            "filtered-out selection must fall back to first visible"
        );
        assert_eq!(sel.selected_id(), sel.filtered_ids().first().copied());
    }

    #[test]
    fn folded_children_rows_stop_hit_testing() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

        let mut sel = TreeSelector::new(
            sample_branch(),
            TreeSelectorTheme::default(),
            TreeSelectorOptions::default(),
        );
        sel.set_screen_origin(0, 0);
        assert!(sel.select_id("b"));
        let _ = sel.render(80);
        assert_eq!(sel.item_index_at_screen_row(3), Some(3), "parent b");
        assert_eq!(sel.item_index_at_screen_row(4), Some(4), "child b1");
        assert_eq!(sel.item_index_at_screen_row(5), Some(5), "child b2");
        sel.handle_input(InputEvent::Key(KeyEvent::new(
            KeyCode::Left,
            KeyModifiers::CONTROL,
        )));
        assert!(sel.is_folded("b"));
        assert_eq!(
            sel.item_index_at_screen_row(4),
            None,
            "stale window guard keeps the folded child row from hitting"
        );
        let _ = sel.render(80);
        assert_eq!(
            sel.item_index_at_screen_row(3),
            Some(3),
            "folded parent row still hits"
        );
        assert_eq!(
            sel.item_index_at_screen_row(4),
            None,
            "folded child row has no item"
        );
        assert_eq!(
            sel.item_index_at_screen_row(5),
            None,
            "folded child row has no item"
        );
    }
}
