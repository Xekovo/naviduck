use super::validation::{member_list, number_value, port_or_default, port_value};

#[test]
fn invalid_ports_and_server_lines_are_errors() {
    assert_eq!(port_value("", "Port").unwrap(), None);
    assert_eq!(port_value("3306", "Port").unwrap(), Some(3306));
    assert!(port_value("3306x", "Port").is_err());
    assert!(port_value("70000", "Port").is_err());
    assert_eq!(port_or_default("", 22, "Port").unwrap(), 22);
    assert_eq!(number_value("30", "Timeout").unwrap(), Some(30));
    assert!(number_value("-1", "Timeout").is_err());
    assert_eq!(member_list("db1:3306\n[::1]:3307\n").unwrap().len(), 2);
    assert!(member_list("db1:3306\nnot a host:port\n").is_err());
}

#[gpui_kit::test]
fn oracle_form_requires_and_preserves_service_name(cx: &mut gpui_kit::TestAppContext) {
    use super::{ConnectionForm, Tab_};
    use gpui_kit::AppContext as _;
    cx.update(|cx| {
        gpui_kit::init(cx);
        naviduck_app_state::init(cx);
        naviduck_session::init(cx);
        naviduck_ui::theme::init(cx);
    });
    let (handle, form) = cx.update(|cx| {
        gpui_kit::open_window(Default::default(), cx, |window, cx| {
            cx.new(|cx| {
                ConnectionForm::new(
                    naviduck_model::connection::Connection::new("oracle"),
                    None,
                    window,
                    cx,
                )
            })
        })
        .unwrap()
    });
    cx.update_window(handle, |_, window, cx| {
        form.update(cx, |f, cx| {
            assert!(!f.tabs(cx).contains(&Tab_::Ssl));
            assert!(!f.tabs(cx).contains(&Tab_::Ssh));
            f.name
                .update(cx, |s, cx| s.set_value("Oracle test", window, cx));
            assert!(f.collect(cx).is_err());
            f.database
                .update(cx, |s, cx| s.set_value("FREEPDB1", window, cx));
            let c = f.collect(cx).unwrap();
            assert_eq!(c.general.port, Some(1521));
            assert_eq!(c.general.database.as_deref(), Some("FREEPDB1"));
            let json = serde_json::to_string(&c).unwrap();
            let restored: naviduck_model::connection::Connection =
                serde_json::from_str(&json).unwrap();
            assert_eq!(restored.general.database, c.general.database);
        });
    })
    .unwrap();
}
