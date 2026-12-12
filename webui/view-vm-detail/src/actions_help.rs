use dioxus::prelude::*;
use firemage_webui_component_controls::Info;

#[component]
pub fn ActionsHelp() -> Element {
    rsx! {
        Info { title: "VM actions",
            dl { class: "key-values",
                dt { "Start" }
                dd { "Prepares as needed, then boots the guest. A Job boots a fresh clone of its base disk and records the run in History." }
                dt { "Start with overrides" }
                dd { "Jobs only: change the command, environment, userdata, metadata or resources for this run. Environment overrides merge over the VM's variables." }
                dt { "Prepare" }
                dd { "Sets up disks and Firecracker without booting the guest." }
                dt { "Launch" }
                dd { "Starts an unconfigured Firecracker process for manual setup. Available only for eligible VMs." }
                dt { "Pause" }
                dd { "Freezes guest execution while keeping its memory and resources." }
                dt { "Resume" }
                dd { "Continues a paused guest from where it stopped." }
                dt { "Shut down" }
                dd { "Sends Ctrl+Alt+Del to request shutdown. Requires guest support." }
                dt { "Force Stop" }
                dd { "Force-stops Firecracker. Unsaved guest data may be lost." }
                dt { "Refresh" }
                dd { "Checks Firecracker and its process to update the displayed VM state." }
                dt { "Rebuild root disk / Refresh base image" }
                dd { "Storage → Root Disk repulls the configured OCI tag or selects another image. Persistent root data is lost; volumes are kept. A Job refresh keeps existing runs and affects future runs." }
                dt { "Duplicate VM" }
                dd { "Copies configuration into a new VM, with fresh addresses if networked. Disks and outputs are not copied." }
                dt { "Delete VM" }
                dd { "Removes the VM, managed disks, runs and outputs. Snapshots are kept unless you choose to delete them too." }
                dt { "Delete run" }
                dd { "Removes one finished run's disk and logs from History. The VM and its base disk are kept." }
                dt { "Save snapshot" }
                dd { "Saves a paused Persistent VM's state, memory, and disks. It stays paused. Jobs have no snapshots." }
                dt { "Restore snapshot" }
                dd { "Replaces a compatible stopped VM's disks and restores saved state. Use Resume to continue." }
            }
        }
    }
}
