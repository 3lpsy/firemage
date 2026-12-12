use super::*;

fn visible(pages: &[Page], admin: bool) -> Vec<Page> {
    pages
        .iter()
        .copied()
        .filter(|page| page.is_visible_to(admin))
        .collect()
}

#[test]
fn profile_menu_lists_account_pages_by_role() {
    assert_eq!(
        visible(&Page::PROFILE, true),
        [Page::Users, Page::Tokens, Page::Activity, Page::Config]
    );
    assert_eq!(
        visible(&Page::PROFILE, false),
        [Page::Tokens, Page::Activity]
    );
    assert!(!Page::SIDEBAR.iter().any(|page| page.is_profile()));
}

#[test]
fn member_sidebar_includes_credentials() {
    assert_eq!(visible(&Page::SIDEBAR, true), Page::SIDEBAR);
    let member = visible(&Page::SIDEBAR, false);
    assert_eq!(member, Page::SIDEBAR);
    assert!(member.contains(&Page::Credentials));
}

#[test]
fn every_navigation_entry_keeps_its_deep_link() {
    for page in Page::SIDEBAR
        .into_iter()
        .chain(Page::PROFILE)
        .chain([Page::Host])
    {
        assert_eq!(Page::from_slug(page.slug()), page);
        assert_eq!(Page::from_slug(&format!("/{}", page.slug())), page);
    }
}

#[test]
fn normalize_path_preserves_paths_and_queries() {
    assert_eq!(normalize_path(""), "/");
    assert_eq!(normalize_path("/"), "/");
    assert_eq!(normalize_path("vms"), "/vms");
    assert_eq!(normalize_path("/vms/demo/overview"), "/vms/demo/overview");
    assert_eq!(
        normalize_path("/vms/worker/logs?level=warn"),
        "/vms/worker/logs?level=warn"
    );
}
