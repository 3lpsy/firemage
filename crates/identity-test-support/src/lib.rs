mod unprivileged;

pub use libtest_mimic::{Arguments, run};

pub fn trial(name: &'static str, fixture: fn() -> anyhow::Result<()>) -> libtest_mimic::Trial {
    libtest_mimic::Trial::test(name, move || {
        unprivileged::run(name, fixture).map_err(|error| format!("{error:#}").into())
    })
}
