mod driver;
mod ports;
mod registry;
mod service;
mod state;
mod sysfs;
mod topology;

pub(crate) use registry::Registry;

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "tests/topology_tests.rs"]
mod topology_tests;
