//! What the search box understands, and which rows pass.

use super::*;

pub(super) struct Row {
    pub(super) item: Item,
    pub(super) selected: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Group {
    Suggested,
    Review,
    Active,
    Shared,
}

impl Group {
    pub(super) const ORDER: [Group; 4] = [Group::Suggested, Group::Review, Group::Active, Group::Shared];
    pub(super) fn of(i: &Item) -> Group {
        if i.suggested {
            Group::Suggested
        } else if i.risk == Risk::Review {
            Group::Review
        } else if !i.category.is_project() {
            Group::Shared
        } else {
            Group::Active
        }
    }
    pub(super) fn label(self) -> &'static str {
        match self {
            Group::Suggested => "Suggested",
            Group::Review => "Check before clearing",
            Group::Active => "Active projects",
            Group::Shared => "Caches, tools and installers",
        }
    }
}

/// A chip in the search box. Filters of the same kind widen the result
/// (Rust or Go); different kinds narrow it (Rust and idle over a month).
#[derive(Clone, PartialEq, Debug)]
pub(super) enum Filter {
    Text(String),
    Section(Group),
    Lang(&'static str),
    Kind(Category),
    IdleOver(u64),
    Larger(u64),
    Drive(PathBuf),
    Project(String),
}

pub(super) const IDLE_CHOICES: [(u64, &str); 4] = [(7, "1 week"), (30, "1 month"), (90, "3 months"), (365, "1 year")];

pub(super) const SIZE_CHOICES: [(u64, &str); 3] = [(100 << 20, "100 MB"), (500 << 20, "500 MB"), (1 << 30, "1 GB")];

pub(super) const KINDS: [Category; 8] = [
    Category::Dependencies,
    Category::BuildOutput,
    Category::Cache,
    Category::GlobalCache,
    Category::Installer,
    Category::Docker,
    Category::Emulator,
    Category::Toolchain,
];

impl Filter {
    pub(super) fn slot(&self) -> u8 {
        match self {
            Filter::Text(_) => 0,
            Filter::Section(_) => 1,
            Filter::Lang(_) => 2,
            Filter::Kind(_) => 3,
            Filter::IdleOver(_) => 4,
            Filter::Larger(_) => 5,
            Filter::Drive(_) => 6,
            Filter::Project(_) => 7,
        }
    }
    pub(super) fn title(&self) -> String {
        match self {
            Filter::Text(s) => format!("\u{201c}{s}\u{201d}"),
            Filter::Section(g) => g.label().into(),
            Filter::Lang(s) => (*s).into(),
            Filter::Project(s) => s.clone(),
            Filter::Kind(c) => cat_name(*c).into(),
            Filter::IdleOver(d) => match IDLE_CHOICES.iter().find(|x| x.0 == *d) {
                Some(x) => format!("Idle over {}", x.1),
                None if *d == 1 => "Idle over 1 day".into(),
                None => format!("Idle over {d} days"),
            },
            Filter::Larger(b) => match SIZE_CHOICES.iter().find(|x| x.0 == *b) {
                Some(x) => format!("Over {}", x.1),
                None if *b >= 1 << 30 && *b % (1 << 30) == 0 => format!("Over {} GB", b >> 30),
                None if *b >= 1 << 30 => format!("Over {:.1} GB", *b as f64 / (1u64 << 30) as f64),
                None => format!("Over {} MB", (b >> 20).max(1)),
            },
            Filter::Drive(p) => p.display().to_string(),
        }
    }
    pub(super) fn kind(&self) -> &'static str {
        match self {
            Filter::Text(_) => "Text",
            Filter::Section(_) => "Section",
            Filter::Lang(_) => "Language",
            Filter::Kind(_) => "Type",
            Filter::IdleOver(_) => "Last used",
            Filter::Larger(_) => "Size",
            Filter::Drive(_) => "Drive",
            Filter::Project(_) => "Project",
        }
    }
    pub(super) fn matches(&self, it: &Item) -> bool {
        match self {
            Filter::Text(q) => {
                let hay = format!("{} {} {} {}", TidyDeps::names(it).0, it.label, it.ecosystem, cat_name(it.category)).to_lowercase();
                q.to_lowercase().split_whitespace().all(|w| hay.contains(w))
            }
            Filter::Section(g) => Group::of(it) == *g,
            Filter::Lang(s) => it.ecosystem == *s,
            Filter::Kind(c) => it.category == *c,
            Filter::IdleOver(d) => it.idle_days.is_some_and(|x| x >= *d),
            Filter::Larger(b) => it.bytes >= *b,
            Filter::Drive(p) => it.path.starts_with(p),
            Filter::Project(s) => it.category.is_project() && TidyDeps::names(it).0 == *s,
        }
    }
}

/// Turns typed values into filters: "500mb", ">2gb", "45d", "6 months".
/// A bare number becomes the kind in `hint` (slot 4 idle, 5 size), or both.
pub(super) fn parse_value(q: &str, hint: Option<u8>) -> Vec<Filter> {
    let q = q.trim().to_lowercase();
    let q = q.trim_start_matches(|c| c == '>' || c == '=').trim_start_matches("over").trim();
    let split = q.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(q.len());
    let Ok(n) = q[..split].parse::<f64>() else { return Vec::new() };
    if n <= 0. {
        return Vec::new();
    }
    let unit = q[split..].trim();
    let size = |mul: u64| Filter::Larger((n * mul as f64) as u64);
    let idle = |mul: f64| Filter::IdleOver((n * mul).round().max(1.) as u64);
    match unit {
        "g" | "gb" | "gib" => vec![size(1 << 30)],
        "m" | "mb" | "mib" => vec![size(1 << 20)],
        "t" | "tb" => vec![size(1 << 40)],
        "d" | "day" | "days" => vec![idle(1.)],
        "w" | "wk" | "week" | "weeks" => vec![idle(7.)],
        "mo" | "mon" | "month" | "months" => vec![idle(30.)],
        "y" | "yr" | "year" | "years" => vec![idle(365.)],
        "" => match hint {
            Some(4) => vec![idle(1.)],
            Some(5) => vec![size(1 << 20)],
            _ => vec![idle(1.), size(1 << 20)],
        },
        _ => Vec::new(),
    }
}

pub(super) fn passes(filters: &[Filter], it: &Item) -> bool {
    (0..8u8).all(|slot| {
        let mut same = filters.iter().filter(|f| f.slot() == slot).peekable();
        if same.peek().is_none() {
            true
        } else if slot == 0 {
            same.all(|f| f.matches(it)) // text narrows
        } else {
            same.any(|f| f.matches(it))
        }
    })
}

/// Filters worth offering for `query`, each with how many items it would show and their size.
/// `editing` is the filter being replaced.
pub(super) fn suggest(rows: &[Row], filters: &[Filter], editing: Option<usize>, query: &str, drives: &[PathBuf]) -> Vec<(Filter, usize, u64)> {
    let q = query.trim().to_lowercase();
    let editing = editing.filter(|&i| i < filters.len());
    let slot = editing.map(|i| filters[i].slot());
    let base: Vec<Filter> = filters.iter().enumerate().filter(|(i, _)| Some(*i) != editing).map(|(_, f)| f.clone()).collect();
    let mut cands: Vec<Filter> = parse_value(&q, slot);
    cands.extend(Group::ORDER.iter().map(|g| Filter::Section(*g)));
    let mut langs: Vec<&'static str> = rows.iter().map(|r| r.item.ecosystem).collect();
    langs.sort();
    langs.dedup();
    cands.extend(langs.into_iter().map(Filter::Lang));
    let parsed = cands.iter().take_while(|f| matches!(f, Filter::IdleOver(_) | Filter::Larger(_))).count();
    cands.extend(KINDS.iter().map(|k| Filter::Kind(*k)));
    cands.extend(IDLE_CHOICES.iter().map(|d| Filter::IdleOver(d.0)));
    cands.extend(SIZE_CHOICES.iter().map(|b| Filter::Larger(b.0)));
    cands.extend(drives.iter().map(|d| Filter::Drive(d.clone())));
    let mut projects: Vec<String> = rows
        .iter()
        .filter(|r| r.item.category.is_project())
        .map(|r| TidyDeps::names(&r.item).0)
        .collect();
    projects.sort();
    projects.dedup();
    cands.extend(projects.into_iter().map(Filter::Project));

    let count = |fs: &[Filter]| rows.iter().filter(|r| passes(fs, &r.item)).fold((0, 0), |(n, b), r| (n + 1, b + r.item.bytes));
    // There can be thousands of projects and this runs on every repaint of the panel, so
    // projects are added up in one pass instead of one pass each.
    let is_project = |f: &Filter| matches!(f, Filter::Project(_));
    let (own, others): (Vec<Filter>, Vec<Filter>) = base.iter().cloned().partition(|f| is_project(f));
    let mut shown = (0, 0);
    let mut per_project: HashMap<String, (usize, u64)> = HashMap::new();
    for r in rows.iter().filter(|r| passes(&others, &r.item)) {
        if own.iter().any(|f| f.matches(&r.item)) {
            shown = (shown.0 + 1, shown.1 + r.item.bytes);
        } else if r.item.category.is_project() {
            let e = per_project.entry(TidyDeps::names(&r.item).0).or_default();
            *e = (e.0 + 1, e.1 + r.item.bytes);
        }
    }
    let with = |f: &Filter| {
        if let Filter::Project(name) = f {
            let (n, b) = per_project.get(name).copied().unwrap_or_default();
            return (shown.0 + n, shown.1 + b);
        }
        let mut fs = base.clone();
        fs.push(f.clone());
        count(&fs)
    };
    let mut out: Vec<(Filter, usize, u64)> = Vec::new();
    for (ci, f) in cands.into_iter().enumerate() {
        let typed = ci < parsed;
        if slot.is_some_and(|s| f.slot() != s) || base.contains(&f) || (!is_project(&f) && out.iter().any(|o| o.0 == f)) {
            continue;
        }
        if !typed && !q.is_empty() && !f.title().to_lowercase().contains(&q) && !f.kind().to_lowercase().starts_with(&q) {
            continue;
        }
        let (n, b) = with(&f);
        if n > 0 || typed {
            out.push((f, n, b));
        }
    }
    if !q.is_empty() {
        out.sort_by_key(|(f, ..)| !(matches!(f, Filter::IdleOver(_) | Filter::Larger(_)) || f.title().to_lowercase().starts_with(&q)));
        if slot.is_none_or(|s| s == 0) {
            let text = Filter::Text(query.trim().to_string());
            let (n, b) = with(&text);
            out.insert(0, (text, n, b));
        }
    } else if let Some(i) = editing {
        // The current value first, as in "replace with…".
        let cur = filters[i].clone();
        out.retain(|o| o.0 != cur);
        let (n, b) = with(&cur);
        out.insert(0, (cur, n, b));
    }
    out
}

/// Rows that "Clear" acts on: ticked, and not hidden by a filter. Nothing you can't see is cleared.
pub(super) fn to_clear(rows: &[Row], filters: &[Filter]) -> Vec<usize> {
    (0..rows.len()).filter(|&i| rows[i].selected && passes(filters, &rows[i].item)).collect()
}

/// A group's checkbox: all, none or some (None) of its rows are ticked. Kept rows, which the
/// checkbox never ticks, don't count against "all".
pub(super) fn group_state(rows: &[Row], members: &[usize], keep: &[PathBuf]) -> Option<bool> {
    let picked = members.iter().filter(|&&i| rows[i].selected).count();
    if picked == 0 {
        Some(false)
    } else if members.iter().all(|&i| rows[i].selected || auto::is_kept(&rows[i].item.path, keep)) {
        Some(true)
    } else {
        None
    }
}

/// What the empty search panel says.
pub(super) fn no_suggestions(rows: usize, scanning: bool, editing: bool) -> &'static str {
    if rows == 0 && scanning {
        "Scanning… Filters show up here as results come in."
    } else if rows == 0 {
        "Scan first, then filter the results here."
    } else if editing {
        "Nothing to swap in. Try a value like 2gb or 45d."
    } else {
        "No more filters to add."
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(path: &str, bytes: u64, selected: bool) -> Row {
        let path = PathBuf::from(path);
        Row {
            item: Item {
                label: path.file_name().unwrap().to_string_lossy().to_string(),
                path,
                ecosystem: "Node.js",
                category: Category::Dependencies,
                risk: Risk::Safe,
                bytes,
                files: 1,
                idle_days: Some(60),
                suggested: selected,
                reason: String::new(),
                cleaner: Default::default(),
                uncommitted: false,
            },
            selected,
        }
    }

    #[test]
    fn clear_never_touches_rows_the_filters_hide() {
        let mut rows = vec![row("/w/shop/node_modules", 5, true), row("/w/blog/node_modules", 7, true), row("/w/blog/dist", 9, false)];
        assert_eq!(to_clear(&rows, &[]), [0, 1]);
        assert_eq!(to_clear(&rows, &[Filter::Project("blog".into())]), [1]);
        assert_eq!(to_clear(&rows, &[Filter::Project("gone".into())]), [] as [usize; 0]);
        // Taking the filter away brings the earlier choice back.
        rows[1].selected = false;
        assert_eq!(to_clear(&rows, &[]), [0]);
    }

    #[test]
    fn a_kept_project_does_not_block_a_groups_checkbox() {
        let rows = vec![row("/w/shop/node_modules", 5, true), row("/w/kept/node_modules", 7, false)];
        let keep = [PathBuf::from("/w/kept")];
        assert_eq!(group_state(&rows, &[0, 1], &keep), Some(true), "everything that can be ticked is ticked");
        assert_eq!(group_state(&rows, &[0, 1], &[]), None);
        assert_eq!(group_state(&rows, &[1], &keep), Some(false));
    }

    #[test]
    fn the_search_panel_never_says_scan_first_during_a_scan() {
        assert!(no_suggestions(0, false, false).starts_with("Scan first"));
        assert!(no_suggestions(0, true, false).contains("Scanning"));
    }

    #[test]
    fn suggestions_count_what_each_filter_would_show() {
        let rows = vec![row("/w/shop/node_modules", 5 << 20, true), row("/w/blog/node_modules", 7 << 20, false), row("/w/blog/dist", 9 << 20, false)];
        let find = |s: &[(Filter, usize, u64)], f: Filter| s.iter().find(|x| x.0 == f).map(|x| (x.1, x.2 >> 20));
        let blog = || Filter::Project("blog".into());
        let shop = || Filter::Project("shop".into());
        let all = suggest(&rows, &[], None, "", &[]);
        assert_eq!(find(&all, blog()), Some((2, 16)));
        assert_eq!(find(&all, Filter::Lang("Node.js")), Some((3, 21)));
        // Two of the same kind widen, different kinds narrow.
        let more = suggest(&rows, &[blog()], None, "", &[]);
        assert_eq!(find(&more, shop()), Some((3, 21)));
        assert_eq!(find(&more, Filter::Section(Group::Suggested)), None);
        assert_eq!(find(&more, Filter::Lang("Node.js")), Some((2, 16)));
        // Text narrows, also on top of other text.
        let typed = suggest(&rows, &[Filter::Text("blog".into())], None, "dist", &[]);
        assert_eq!((typed[0].0.clone(), typed[0].1), (Filter::Text("dist".into()), 1));
        // Replacing a filter starts from the others only.
        let swap = suggest(&rows, &[blog()], Some(0), "", &[]);
        assert_eq!((swap[0].0.clone(), swap[0].1), (blog(), 2));
        assert_eq!(find(&swap, shop()), Some((1, 5)));
    }

    /// The panel is recounted several times a second during a scan.
    #[test]
    fn suggestions_stay_fast_with_many_projects() {
        let rows: Vec<Row> = (0..3000).map(|i| row(&format!("/w/project-{i}/node_modules"), 1 << 20, false)).collect();
        let started = Instant::now();
        assert!(suggest(&rows, &[], None, "", &[]).len() > 3000);
        let took = started.elapsed();
        assert!(took < Duration::from_millis(if cfg!(debug_assertions) { 1000 } else { 100 }), "{took:?}");
    }

    #[cfg(windows)]
    #[test]
    fn drive_filter_ignores_letter_case() {
        assert!(Filter::Drive("D:\\".into()).matches(&row("d:\\w\\shop\\node_modules", 5, false).item));
    }
}
