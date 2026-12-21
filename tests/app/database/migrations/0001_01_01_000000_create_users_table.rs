use laravel::db::Transaction;

/// The users that `tests/sanctum.rs` signs in, by a token or the session, with the phone number
/// that must never reach Sentry.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("users", |table| {
            table.id();
            table.string("phone").unique();
            table.string("password").nullable();
            table.remember_token();
            table.timestamps();
        })
        .await
}
