//! Screens 34–39 (guests and teams) against the reference grids.

mod common;

use hal_ui::screens::teams_guests;

#[test]
fn admin_guests_matches() {
    common::assert_screen("34_admin_guests.f0", &teams_guests::admin_guests(0));
}

#[test]
fn guest_experience_matches() {
    common::assert_screen("35_guest_experience.f0", &teams_guests::guest_side(0));
}

#[test]
fn admin_teams_matches() {
    common::assert_screen("36_admin_teams.f0", &teams_guests::admin_teams(0));
}

#[test]
fn team_sharing_matches() {
    common::assert_screen("37_team_sharing.f0", &teams_guests::team_sharing(0));
}

#[test]
fn member_teams_matches() {
    common::assert_screen("38_member_teams.f0", &teams_guests::member_teams(0));
}

#[test]
fn settings_sharing_matches() {
    common::assert_screen("39_settings_sharing.f0", &teams_guests::settings_sharing(0));
}
