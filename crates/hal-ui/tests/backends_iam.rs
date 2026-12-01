//! Screens 08–16 (setup, backends, IAM) against the reference grids.

mod common;

use hal_ui::screens::backends_iam;

#[test]
fn onboarding_matches_reference() {
    common::assert_screen("08_onboarding.f0", &backends_iam::onboarding(0));
}

#[test]
fn api_key_matches_reference() {
    common::assert_screen("09_api_key.f0", &backends_iam::api_key(0));
}

#[test]
fn local_inference_matches_reference() {
    common::assert_screen("10_local_inference.f0", &backends_iam::local(0));
}

#[test]
fn model_settings_matches_reference() {
    common::assert_screen("11_model_settings.f0", &backends_iam::model_settings(0));
}

#[test]
fn admin_users_matches_reference() {
    common::assert_screen("12_admin_users.f0", &backends_iam::admin_users(0));
}

#[test]
fn admin_issue_key_matches_reference() {
    common::assert_screen("13_admin_issue_key.f0", &backends_iam::admin_issue(0));
}

#[test]
fn admin_roles_matches_reference() {
    common::assert_screen("14_admin_roles.f0", &backends_iam::admin_roles(0));
}

#[test]
fn admin_requests_matches_reference() {
    common::assert_screen("15_admin_requests.f0", &backends_iam::admin_requests(0));
}

#[test]
fn member_limits_matches_reference() {
    common::assert_screen("16_member_limits.f0", &backends_iam::member_limits(0));
}

#[test]
fn registry_lists_all_nine() {
    let ids: Vec<_> = backends_iam::registry().into_iter().map(|e| e.0).collect();
    assert_eq!(ids.len(), 9);
    assert_eq!(ids[0], "08_onboarding");
    assert_eq!(ids[8], "16_member_limits");
}
