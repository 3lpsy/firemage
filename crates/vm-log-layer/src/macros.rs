/// An info span that ties the work inside it to a VM's log under `source`, a `VmLogSource`
/// variant: `vm_span!(row.id, Mount, mount = %mount_id)`. Extra fields follow `info_span!` syntax.
#[macro_export]
macro_rules! vm_span {
    ($vm:expr, $source:ident $(, $($field:tt)+)?) => {
        $crate::__tracing::info_span!(
            "vm",
            vm = %$vm,
            log_source = $crate::VmLogSource::$source.as_str()
            $(, $($field)+)?
        )
    };
}
