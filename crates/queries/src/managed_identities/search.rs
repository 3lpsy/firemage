use sea_orm::sea_query::ExprTrait;
use sea_orm::sea_query::{Expr, IntoColumnRef, LikeExpr, SimpleExpr};

// Search text is a literal substring; SQL wildcard characters have no special meaning.
pub(super) fn literal_contains(column: impl IntoColumnRef, text: &str) -> SimpleExpr {
    let escaped = text
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_");
    Expr::col(column).like(LikeExpr::new(format!("%{escaped}%")).escape('\\'))
}
