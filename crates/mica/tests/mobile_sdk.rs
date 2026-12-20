use microsystem_mica::{ErrorValue, Host, Value, Vm, compile_with_prelude, stdlib};

const SDK: &str = include_str!("../../../services/mica/src/gui/app.mica");
const CAPTURE_1: &str = include_str!("../../../assets/mica/mobile-capture-v1.mica");
const CAPTURE_2: &str = include_str!("../../../assets/mica/mobile-capture-v2.mica");
const REVIEW_1: &str = include_str!("../../../assets/mica/mobile-review-v1.mica");
const REVIEW_2: &str = include_str!("../../../assets/mica/mobile-review-v2.mica");

struct Session<'a> {
    events: std::slice::Iter<'a, (&'a str, &'a str)>,
    replies: Vec<Option<String>>,
    closed: bool,
}

impl Host for Session<'_> {
    fn call(&mut self, name: &str, args: &[Value]) -> Result<Vec<Value>, ErrorValue> {
        match name {
            "_gui_window" => Ok(vec![Value::Bool(true)]),
            "_gui_app_next" => {
                let (event, text) = self.events.next().copied().unwrap_or(("close", ""));
                Ok(vec![
                    Value::String(event.into()),
                    Value::String(text.into()),
                ])
            }
            "_gui_app_reply" => {
                let [_, data, Value::String(view)] = args else {
                    panic!("managed app did not return view text");
                };
                assert!(view.len() <= 512);
                let value = match data {
                    Value::Nil => None,
                    Value::String(data) if data.len() <= 4096 => Some(data.clone()),
                    _ => panic!("private data exceeds quota or is not text"),
                };
                let ok = value.is_some();
                self.replies.push(value);
                Ok(vec![Value::Bool(ok)])
            }
            "_gui_close" => {
                assert!(!self.closed);
                self.closed = true;
                Ok(Vec::new())
            }
            _ => stdlib::call(name, args).expect("unexpected app access"),
        }
    }
    fn now_ns(&mut self) -> u64 {
        0
    }
}

fn run(source: &str, events: &[(&str, &str)]) -> Vec<Option<String>> {
    let code = compile_with_prelude(SDK, source).unwrap();
    let mut session = Session {
        events: events.iter(),
        replies: Vec::new(),
        closed: false,
    };
    Vm::new(&code, &mut session).run().unwrap();
    assert!(session.closed && session.events.len() == 0);
    assert_eq!(session.replies.len(), events.len());
    session.replies
}

#[test]
fn approved_update_migrates_distinct_data_and_repeated_exports_preserve_it() {
    for (v1, v2, tag, summary, export) in [
        (CAPTURE_1, CAPTURE_2, "A", "现场📝", "摘录 · 现场📝"),
        (
            REVIEW_1,
            REVIEW_2,
            "B",
            "3 字 · 现场📝",
            "已复核 · 3 字 · 现场📝",
        ),
    ] {
        let old = run(v1, &[("start", ""), ("import", "现场📝"), ("export", "")]);
        let original = format!("{tag}1\n{summary}");
        assert_eq!(old, [Some(String::new()), Some(original.clone()), None]);
        let migrated = format!("{tag}2\n{summary}");
        let new = run(v2, &[("start", &original), ("export", ""), ("export", "")]);
        assert_eq!(
            new,
            [
                Some(migrated.clone()),
                Some(export.into()),
                Some(export.into())
            ]
        );
        assert_eq!(run(v2, &[("start", &migrated)]), [Some(migrated)]);
        assert_eq!(run(v1, &[("start", &original)]), [Some(original)]);
    }
}

#[test]
fn managed_apps_reject_unknown_state_and_bound_multibyte_imports() {
    let input = "📝".repeat(1024);
    for app in [CAPTURE_1, CAPTURE_2, REVIEW_1, REVIEW_2] {
        assert_eq!(run(app, &[("start", "other format")]), [None]);
        let records = run(app, &[("start", ""), ("import", &input)]);
        assert!(records[1].as_ref().unwrap().ends_with(&"📝".repeat(480)));
    }
    for (app, wrong_format) in [
        (CAPTURE_1, "A2\nnewer"),
        (REVIEW_1, "B2\nnewer"),
        (CAPTURE_2, "B1\nother app"),
        (REVIEW_2, "A1\nother app"),
    ] {
        assert_eq!(run(app, &[("start", wrong_format)]), [None]);
    }
}

#[test]
fn rejected_import_keeps_prior_state_and_relaunch_uses_only_committed_data() {
    // A callback can decline an import before sending private data to MFS.
    let app = r#"
        local mobile = require("mobile")
        mobile.run("test", function(action, input, current)
            if action == "start" then return input, "ready" end
            if action == "import" then return nil, "invalid data" end
            return current, "export"
        end)
    "#;
    let events = [("start", "first"), ("import", "second"), ("export", "")];
    assert_eq!(
        run(app, &events),
        [Some("first".into()), None, Some("first".into())]
    );

    // A later MFS failure closes the session. The next START can only see
    // the persisted snapshot even though the previous VM returned a new one.
    let committed = "A2\n旧稿";
    let changed = run(CAPTURE_2, &[("start", committed), ("import", "新稿")]);
    assert_eq!(changed[1].as_deref(), Some("A2\n新稿"));
    let resumed = run(CAPTURE_2, &[("start", committed), ("export", "")]);
    assert_eq!(resumed[1].as_deref(), Some("摘录 · 旧稿"));
    let fresh = run(CAPTURE_2, &[("start", ""), ("export", "")]);
    assert_eq!(fresh[1], None);
}
