mod common;

use hal_ui::screens::limits_more;

#[test]
fn context_cache() {
    common::assert_screen("24_context_cache.f0", &limits_more::context(0));
}

#[test]
fn budgets() {
    common::assert_screen("25_budgets.f0", &limits_more::budgets(0));
}

#[test]
fn refusals_errors() {
    common::assert_screen("26_refusals_errors.f0", &limits_more::refusals(0));
}

#[test]
fn batch_schedule() {
    common::assert_screen("27_batch_schedule.f0", &limits_more::batch(0));
}

#[test]
fn computer_browser() {
    common::assert_screen("28_computer_browser.f0", &limits_more::computer(0));
}

#[test]
fn files_citations() {
    common::assert_screen("29_files_citations.f0", &limits_more::files(0));
}

#[test]
fn memory_advisor() {
    common::assert_screen("30_memory_advisor.f0", &limits_more::memory_adv(0));
}

#[test]
fn skills() {
    common::assert_screen("31_skills.f0", &limits_more::skills(0));
}

#[test]
fn admin_security() {
    common::assert_screen("32_admin_security.f0", &limits_more::admin_sec(0));
}
