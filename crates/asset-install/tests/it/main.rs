#![cfg(test)]

#[cfg(target_os = "linux")]
mod common;
mod confinement;
mod files;
mod install;
mod permissions;
