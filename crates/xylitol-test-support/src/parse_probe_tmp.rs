#[test]
fn probe_parse() {
    for cap in ["app-tui-preview", "test-fake-provider"] {
        let path = xylitol_test_support::spec_table::spec_path(cap);
        let text = std::fs::read_to_string(&path).unwrap();
        let lang = text.lines().find_map(|l| l.trim().strip_prefix("# language:").map(|s| s.trim().to_string())).unwrap_or("zh-CN".into());
        eprintln!("{cap} lang={lang}");
        for l in ["zh-CN", "en"] {
            let env = gherkin::GherkinEnv::new(l).unwrap();
            match gherkin::Feature::parse_path(&path, env) {
                Ok(_) => eprintln!("  {l}: OK"),
                Err(e) => eprintln!("  {l}: ERR {e}"),
            }
        }
    }
}
