mod frame;
mod limits;
mod main_link;
mod messages;
mod modes;
mod sessions;
mod validate;
mod volumes;

pub use frame::{
    FrameDecoder, MAX_DATA_BYTES, MAX_FRAME_BYTES, decode_data, encode_data, read_frame,
    write_frame,
};
pub use limits::{
    DEFAULT_MAX_SESSIONS, DEFAULT_SCROLLBACK_KIB, MAX_DETACHED_TIMEOUT_SECS, MAX_SCROLLBACK_KIB,
    MAX_SESSIONS, MAX_TERMINAL_CONFIG_BYTES, MAX_TOTAL_SCROLLBACK_KIB, MainConfig, TerminalConfig,
    validate_limits,
};
pub use main_link::{MAIN_DONE_WAIT, MAIN_SOCKET, MAX_MAIN_FRAME_BYTES, MainReply, MainRequest};
pub use messages::{ClientMessage, PORT, SESSION_VERSION, ServerMessage, VERSION};
pub use modes::TerminalModes;
pub use sessions::{
    DetachReason, MAX_PROGRAM_BYTES, NO_SUCH_SESSION, SessionExit, SessionInfo, SessionState,
    is_valid_program, program_summary,
};
pub use validate::{
    MAX_USER_BYTES, RESERVED_SESSION, validate_attach, validate_command, validate_cwd,
    validate_open, validate_session_name, validate_session_version, validate_size, validate_user,
};
pub use volumes::{
    GuestVolume, MAX_VOLUMES, VOLUMES_FILE, is_within, validate_volume_name, validate_volume_path,
    validate_volumes,
};

#[cfg(test)]
mod tests;
