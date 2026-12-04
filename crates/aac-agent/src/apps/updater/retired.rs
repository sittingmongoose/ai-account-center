use super::{AppRow, AppUpdater, BoxFuture, Context, Detection, Installed, UpdateFailure};

pub(super) static CURSOR_CLI: Retired = Retired("cursor-cli");

pub(super) struct Retired(&'static str);

impl AppUpdater for Retired {
    fn app_id(&self) -> &'static str {
        self.0
    }

    fn detect<'a>(&'a self, _cx: &'a Context) -> BoxFuture<'a, Detection> {
        Box::pin(async { Detection::Absent })
    }

    fn update<'a>(
        &'a self,
        _cx: &'a Context,
        _install: &'a Installed,
    ) -> BoxFuture<'a, Result<AppRow, UpdateFailure>> {
        Box::pin(async { Err(UpdateFailure::new("unsupported")) })
    }
}
