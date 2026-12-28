use gpui_kit::TestAppContext;

use super::{links::How, page_tests::*};
use crate::{
    board::tests::press,
    window_tabs::{
        InTab,
        tests::{opened, tabs},
    },
};

#[gpui_kit::test]
fn pages_of_confluence(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 3);
    let url = |id: u64| format!("{}/wiki/pages/viewpage.action?pageId={id}", SITE);
    follow(&mut app, &url(2), How::Tab(InTab::Behind));
    follow(&mut app, &url(4), How::Tab(InTab::Behind));
    let work = format!("{}/browse/AB-3", SITE);
    follow(&mut app, &work, How::Tab(InTab::Behind));
    let all = ["*Links", "Long page", "Below it", "AB-3"];
    assert_eq!(tabs(&mut app), all);
    assert_eq!(main(&mut app), Some(3));
    // One at the side belongs to this tab.
    follow(&mut app, &url(4), How::Side);
    press(&mut app, "secondary-2");
    assert_eq!(main(&mut app), Some(2));
    assert_eq!(side(&mut app), None);
    scroll_to(&mut app, 30);
    let at = top(&mut app);
    press(&mut app, "secondary-1");
    assert_eq!(side(&mut app), Some(4));
    press(&mut app, "secondary-2");
    assert_eq!(top(&mut app), at);
    press(&mut app, "secondary-4");
    assert_eq!(opened(&mut app), Some(3));
    app.restart();
    assert_eq!(tabs(&mut app), ["Links", "Long page", "Below it", "*AB-3"]);
}
