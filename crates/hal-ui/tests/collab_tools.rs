mod common;

use hal_ui::screens::collab_tools;

#[test]
fn commons_hit() {
    common::assert_screen("17_commons_hit.f0", &collab_tools::commons_hit(0));
}

#[test]
fn commons_save() {
    common::assert_screen("18_commons_save.f0", &collab_tools::commons_save(0));
}

#[test]
fn commons_browse() {
    common::assert_screen("19_commons_browse.f0", &collab_tools::commons_browse(0));
}

#[test]
fn claude_bridge() {
    common::assert_screen("20_claude_bridge.f0", &collab_tools::claude_bridge(0));
}

#[test]
fn claude_states() {
    common::assert_screen(
        "21_claude_bridge_states.f0",
        &collab_tools::claude_states(0),
    );
}

#[test]
fn mcp_manager() {
    common::assert_screen("22_mcp_manager.f0", &collab_tools::mcp_manager(0));
}

#[test]
fn tools() {
    common::assert_screen("23_tools_parallel.f0", &collab_tools::tools(0));
}
