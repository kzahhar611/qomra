//! The app list as the page shows it: what is searched, what is filtered out, the order, the pages.

use std::collections::HashMap;

use crate::model::Kind;
use crate::pc::{Row, Signed};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sort {
    Name,
    Size,
    Installed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Filter {
    /// Only this kind; `Desktop` includes folders the user added.
    pub kind: Option<Kind>,
    /// Only apps whose own program has no valid signature. One that could not be checked is not called unsigned.
    pub unsigned: bool,
}

pub fn arrange(rows: &[Row], query: &str, filter: Filter, (by, up): (Sort, bool), signed: &HashMap<String, Option<Signed>>) -> Vec<usize> {
    let q = query.trim().to_lowercase();
    let mut out: Vec<usize> = (0..rows.len())
        .filter(|&i| {
            let a = &rows[i].app;
            let kind = match filter.kind {
                None => true,
                Some(Kind::Store) => a.kind == Kind::Store,
                Some(_) => a.kind != Kind::Store,
            };
            let sign = !filter.unsigned || matches!(signed.get(&a.id), Some(Some(Signed::No | Signed::Broken)));
            !a.hidden && kind && sign && (q.is_empty() || a.name.to_lowercase().contains(&q) || a.publisher.to_lowercase().contains(&q))
        })
        .collect();
    out.sort_by(|&x, &y| {
        let (a, b) = (&rows[x].app, &rows[y].app);
        let name = || a.name.to_lowercase().cmp(&b.name.to_lowercase());
        // what is not known goes last either way
        fn known<T: Ord>(a: Option<T>, b: Option<T>, up: bool) -> std::cmp::Ordering {
            match (a, b) {
                (Some(a), Some(b)) => if up { a.cmp(&b) } else { b.cmp(&a) },
                (a, b) => b.is_some().cmp(&a.is_some()),
            }
        }
        match by {
            Sort::Name => if up { name() } else { name().reverse() },
            Sort::Size => known(a.size, b.size, up).then_with(name),
            Sort::Installed => known(a.installed, b.installed, up).then_with(name),
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::App;

    fn row(name: &str, publisher: &str, size: Option<u64>, kind: Kind) -> Row {
        let mut app = App::named(name, publisher);
        app.size = size;
        app.kind = kind;
        Row { app, protected: None }
    }

    fn rows() -> Vec<Row> {
        let mut hidden = row("part", "", None, Kind::Desktop);
        hidden.app.hidden = true;
        vec![row("beta", "Acme", Some(5), Kind::Desktop), row("Alpha", "", None, Kind::Store), row("gamma", "acme", Some(9), Kind::Portable), hidden]
    }

    #[test]
    fn search_filter_and_order() {
        let (r, none) = (rows(), HashMap::new());
        let f = Filter::default();
        assert_eq!(arrange(&r, "", f, (Sort::Name, true), &none), [1, 0, 2]);
        assert_eq!(arrange(&r, " ACME ", f, (Sort::Name, true), &none), [0, 2]);
        assert_eq!(arrange(&r, "", f, (Sort::Size, false), &none), [2, 0, 1]);
        assert_eq!(arrange(&r, "", f, (Sort::Size, true), &none), [0, 2, 1], "an unknown size stays last");
        assert_eq!(arrange(&r, "", Filter { kind: Some(Kind::Store), ..f }, (Sort::Name, true), &none), [1]);
        assert_eq!(arrange(&r, "", Filter { kind: Some(Kind::Desktop), ..f }, (Sort::Name, true), &none), [0, 2]);
        let signed = HashMap::from([(r[0].app.id.clone(), Some(Signed::No)), (r[1].app.id.clone(), Some(Signed::Valid)), (r[2].app.id.clone(), None)]);
        assert_eq!(arrange(&r, "", Filter { unsigned: true, ..f }, (Sort::Name, true), &signed), [0]);
    }
}
