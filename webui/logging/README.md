# Browser logging

The application initializes this crate before Dioxus. One subscriber writes local console logs
and forwards each ERROR event (callsite, message and fields) to the runtime-gated browser RUM
bridge, whose loader redacts credentials. The panic hook sends the panic message and location and
preserves local diagnostics; an uncaught Wasm abort may also create an independent SDK runtime
error. Session replay stays off.
