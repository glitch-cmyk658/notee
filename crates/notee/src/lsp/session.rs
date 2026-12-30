use std::io::{self, BufReader, ErrorKind};
use std::path::Path;
use std::sync::mpsc;
use std::thread;

use notee_core::NoteeError;

use super::{Event, Server};
use crate::lsp_rpc::read_message;

pub fn run(root: Option<&Path>) -> Result<(), NoteeError> {
    let settings = crate::settings::global()?;
    let py_enabled = settings.lsp.python || std::env::var_os(crate::lsp_py::PY_LSP_ENV).is_some();
    let mut server = Server::new(root.map(Path::to_path_buf), py_enabled);
    let (tx, rx) = mpsc::channel::<Event>();
    let client_tx = tx.clone();
    thread::spawn(move || {
        let stdin = io::stdin();
        let mut reader = BufReader::new(stdin.lock());
        loop {
            let result = read_message(&mut reader);
            let stop = matches!(&result, Ok(None))
                || matches!(&result, Err(error) if error.kind() == ErrorKind::InvalidData);
            if client_tx.send(Event::Client(result)).is_err() {
                break;
            }
            if stop {
                break;
            }
        }
    });
    let stdout = io::stdout();
    let mut writer = stdout.lock();
    let result = server.serve(rx, tx, &mut writer);
    server.close_py();
    let code = result.map_err(|source| NoteeError::io("<lsp>", source))?;
    if code != 0 {
        std::process::exit(code);
    }
    Ok(())
}
