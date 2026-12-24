// Integration test run inside a fresh laravel/rust skeleton app.
use laravel::testing::prelude::*;

fn create() -> Application {
    app::testing::configure()
        .with_envs([
            ("PK_COURIER_ENV", "sandbox"),
            ("PK_COURIER_FAKE", "true"),
            ("TCS_CLIENT_ID", "fake-client"),
            ("TCS_CLIENT_SECRET", "fake-secret"),
            ("TCS_USERNAME", "fake-user"),
            ("TCS_PASSWORD", "fake-pass"),
            ("TCS_ACCOUNT_NO", "ACC-FAKE"),
            ("TCS_COST_CENTER", "CC-FAKE"),
        ])
        .create()
}

#[laravel::test(app = create)]
async fn book_label_poll_through_the_app(app: Application) {
    app.get("/api/courier/demo")
        .await
        .assert_ok()
        .assert_see("FAKE00000001")
        .assert_see("\"label_pdf\":true")
        .assert_see("\"changes\":2")
        .assert_see("\"status\":\"delivered\"")
        .assert_see("\"tcs\"")
        .assert_dont_see("fake-secret");
}
