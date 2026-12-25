use super::Error;
use crate::run::RunError;

#[test]
fn a_failed_window_open_prints_its_causes_then_the_advice() {
    let source = RunError::InitRpc {
        source: tarpc::client::RpcError::Shutdown,
        location: snafu::location!(),
    };
    let printed = format!("{:?}", Error::Run { source });

    let (causes, advice) = printed.split_once('\n').expect("advice on its own line");
    assert!(causes.starts_with("Could not open a window on the editor server: "), "{causes}");
    assert!(advice.starts_with("This usually means the running server is from an incompatible"));
}
