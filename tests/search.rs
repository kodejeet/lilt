use lilt::{
    catalog::App,
    search::{Index, MAX_QUERY, MAX_RESULTS},
};

fn app(id: &str, name: &str) -> App {
    App {
        id: id.into(),
        name: name.into(),
        icon: None,
    }
}

fn index(names: &[&str]) -> Index {
    Index::new(names.iter().map(|name| app(name, name)).collect())
}

fn results<'a>(index: &'a Index, input: &str) -> Vec<&'a str> {
    index
        .top(input, MAX_RESULTS)
        .into_iter()
        .flatten()
        .map(|i| index.app(i).name.as_ref())
        .collect()
}

#[test]
fn requested_examples_win_against_other_apps() {
    let apps = index(&[
        "Terminal",
        "Brave Browser",
        "Kitty",
        "Firefox",
        "Visual Studio Code",
        "Settings",
        "Google Chrome",
        "XTerm",
        "Files",
        "Videos",
        "Calendar",
        "Krita",
    ]);
    for (input, expected) in [
        ("bave", "Brave Browser"),
        ("barve", "Brave Browser"),
        ("kity", "Kitty"),
        ("firfx", "Firefox"),
        ("vsc", "Visual Studio Code"),
        ("stng", "Settings"),
        ("chrme", "Google Chrome"),
        ("term", "Terminal"),
    ] {
        assert_eq!(results(&apps, input).first(), Some(&expected), "{input}");
    }
}

#[test]
fn exact_word_prefix_substring_and_typo_are_ordered() {
    let apps = index(&["Terma", "XTerm", "Term", "Team", "My Term", "Terminal"]);
    assert_eq!(
        results(&apps, "TERM"),
        ["Term", "My Term", "Terma", "Terminal", "XTerm", "Team"]
    );
    assert_eq!(results(&apps, "myter"), ["My Term"]);
    assert_eq!(
        results(&apps, "erm"),
        ["Term", "Terma", "Terminal", "XTerm", "My Term"]
    );
}

#[test]
fn unicode_compatibility_case_folding_and_canonical_composition() {
    let apps = index(&["Café", "Straße", "設定", "Терминал", "C++", "C#"]);
    for (query, name) in [
        ("CAFE\u{301}", "Café"),
        ("STRASSE", "Straße"),
        ("設定", "設定"),
        ("терм", "Терминал"),
        ("Ｃ＋＋", "C++"),
        ("c#", "C#"),
    ] {
        assert_eq!(results(&apps, query).first(), Some(&name));
    }
}

#[test]
fn reject_short_typos_scattered_letters_and_truncation() {
    let apps = index(&["Firefox", "Settings", "Visual Studio Code"]);
    for query in ["fr", "vzz", "vde", "zxqv", "----"] {
        assert!(results(&apps, query).is_empty(), "{query}");
    }
    let long = "a".repeat(MAX_QUERY);
    assert!(results(&index(&[&long]), &(long.clone() + "b")).is_empty());
}

#[test]
fn top_k_keeps_late_better_hits_and_stable_ties_by_id() {
    let mut entries: Vec<_> = (0..40)
        .map(|i| app(&format!("{i:02}"), "A Terminal"))
        .collect();
    entries.reverse();
    entries.push(app("01", "Duplicate"));
    entries.push(app("z", "Terminal"));
    let apps = Index::new(entries);
    let hits: Vec<_> = apps
        .top("terminal", 6)
        .into_iter()
        .flatten()
        .map(|i| apps.app(i).id.as_ref())
        .collect();
    assert_eq!(hits, ["z", "00", "01", "02", "03", "04"]);
    assert!(results(&apps, "duplicate").is_empty());
    assert_eq!(results(&apps, "").len(), MAX_RESULTS);
    assert_eq!(apps.top("term", 0), [None; MAX_RESULTS]);
    assert!(results(&Index::new(vec![]), "").is_empty());
}

#[test]
fn tight_result_limits_preserve_full_ranking_prefixes() {
    let apps = index(&[
        "Term",
        "Terminal",
        "Terminal Emulator",
        "XTerm",
        "Team",
        "System Terminal",
        "Brave Browser",
        "Brava",
        "Chrome",
        "Braving",
        "Visual Studio Code",
        "Visual Studio",
        "Visual Styling Console",
        "Tools",
        "Text Editor",
        "Timing",
        "Τερματικό",
        "Straße",
    ]);
    for input in [
        "", "t", "te", "term", "team", "bave", "brave", "vs", "vsc", "strasse", "τερμ", "timng",
    ] {
        let full = apps.top(input, MAX_RESULTS);
        for k in 1..MAX_RESULTS {
            let limited = apps.top(input, k);
            assert_eq!(&limited[..k], &full[..k], "query {input}, k={k}");
            assert!(limited[k..].iter().all(Option::is_none));
        }
    }
}
