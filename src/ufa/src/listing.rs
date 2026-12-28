//! The one way a list command reads a collection.
//!
//! A list command shows either one page of a collection or all of it. This
//! module holds that choice and the reads behind it, so the four list
//! commands do not each carry their own copy of the branch.

use anyhow::Result;
use serde::{de::DeserializeOwned, Serialize};

use crate::{
    client::UnifiClient,
    models::Page,
    output::{render_page_listing, render_whole_listing, OutputFormat, Report},
    pagination::fetch_all_matching,
    sorting::{SortPlan, Sortable},
};

/// Which part of a collection a list command shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Selection {
    /// One page: at most `limit` items, from `offset`.
    Page { limit: u32, offset: u64 },
    /// Every item of the collection, read page by page.
    All,
}

impl Selection {
    /// The selection that the flags of a list command name.
    ///
    /// # Arguments
    ///
    /// * `limit` - The value of `--limit`.
    /// * `offset` - The value of `--offset`.
    /// * `all` - Whether the user gave `--all`.
    ///
    /// # Returns
    ///
    /// [`Selection::All`] when `all` is true, and otherwise the page that
    /// `limit` and `offset` name. The command line refuses `--all` beside
    /// `--limit` or `--offset`, so `limit` and `offset` are defaults when
    /// `all` is true.
    pub fn from_flags(limit: u32, offset: u64, all: bool) -> Self {
        if all {
            Self::All
        } else {
            Self::Page { limit, offset }
        }
    }
}

/// The note that says why a listing of an empty collection, a page or the
/// whole collection, shows nothing.
///
/// # Arguments
///
/// * `items` - The plural name of the items, for example `"sites"`.
/// * `filtered` - Whether the request carried a filter.
///
/// # Returns
///
/// `No {items} found.`, or `No {items} match the filter.` when `filtered`.
pub fn empty_collection_note(items: &str, filtered: bool) -> String {
    if filtered {
        format!("No {items} match the filter.")
    } else {
        format!("No {items} found.")
    }
}

/// Read the part of the collection at `path` that `selection` names, sort it,
/// and render it.
///
/// The sort orders the items that the selection reads and no others. The API
/// has no parameter for an order, so `--limit` and `--offset` select a page in
/// the order of the API, whatever the sort is.
///
/// # Arguments
///
/// * `client` - The controller client to read the collection with.
/// * `path` - Collection path relative to the API root.
/// * `filter` - The API's filter expression, if the user gave one. Each
///   request carries it.
/// * `items` - The plural name of the items of the collection, as a note
///   names them, for example `"sites"`.
/// * `selection` - The part of the collection to show.
/// * `sort` - The order of the items.
/// * `format` - The output format the user asked for.
///
/// # Returns
///
/// The rendered listing. A page carries a note when it leaves items out. A
/// whole collection carries no note, unless it holds no item. A page of a
/// collection that holds no item gets the same note as a whole listing: one
/// note says that nothing was found, or that nothing matches the filter.
///
/// # Errors
///
/// Returns an error if a request fails, if an answer cannot be parsed, or if
/// the listing cannot be rendered.
pub async fn list_collection<T>(
    client: &UnifiClient,
    path: &str,
    filter: Option<&str>,
    items: &str,
    selection: Selection,
    sort: &SortPlan<T>,
    format: OutputFormat,
) -> Result<Report>
where
    T: Sortable + DeserializeOwned + Serialize,
    T::Row: Serialize + for<'a> From<&'a T>,
{
    let (report, collection_is_empty) = match selection {
        Selection::Page { limit, offset } => {
            let limit = limit.to_string();
            let offset = offset.to_string();
            let mut params: Vec<(&str, &dyn std::fmt::Display)> =
                vec![("limit", &limit), ("offset", &offset)];
            if let Some(expression) = filter.as_ref() {
                params.push(("filter", expression));
            }

            let mut page: Page<T> = client.get_with_params(path, &params).await?;
            page.data = sort.apply(page.data);
            (
                render_page_listing::<T, T::Row>(&page, format)?,
                page.collection_is_empty(),
            )
        }
        Selection::All => {
            let found: Vec<T> = sort.apply(fetch_all_matching(client, path, filter).await?);
            (
                render_whole_listing::<T, T::Row>(&found, format)?,
                found.is_empty(),
            )
        }
    };

    if collection_is_empty {
        Ok(report.with_note(empty_collection_note(items, filter.is_some())))
    } else {
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::Site;
    use crate::sorting::testing::flags;
    use crate::test_server::{json_response, Answer, TestServer};
    use uuid::Uuid;

    /// The API key a test hands the client. Nothing reads it back.
    const API_KEY: &str = "an-api-key";

    /// One site, as the API writes it.
    const SITE: &str = r#"{"id":"00000000-0000-0000-0000-000000000004","internalReference":"default","name":"Home"}"#;

    /// A page of a collection that holds nothing.
    const EMPTY_PAGE: &str = r#"{"offset":0,"limit":25,"count":0,"totalCount":0,"data":[]}"#;

    /// The first page of 25 sites, as `ufa sites` asks for it.
    const FIRST_PAGE: Selection = Selection::Page {
        limit: 25,
        offset: 0,
    };

    /// Read `EMPTY_PAGE` through `list_collection` with the filter and format given.
    async fn list_empty_page(filter: Option<&str>, format: OutputFormat) -> Report {
        let server = TestServer::replying(&json_response(EMPTY_PAGE)).await;
        let client = UnifiClient::new(server.origin(), API_KEY, false).expect("a loopback URL");
        list_collection::<Site>(
            &client,
            "sites",
            filter,
            "sites",
            FIRST_PAGE,
            &SortPlan::default(),
            format,
        )
        .await
        .expect("the controller answered the page")
    }

    /// `--all` reads each page, and the report holds each item and no note.
    #[tokio::test]
    async fn all_reads_every_page_and_adds_no_note() {
        let first = format!(
            r#"{{"offset":0,"limit":200,"count":2,"totalCount":3,"data":[{SITE},{SITE}]}}"#
        );
        let second =
            format!(r#"{{"offset":2,"limit":200,"count":1,"totalCount":3,"data":[{SITE}]}}"#);
        let routes: Vec<(String, Answer)> = vec![
            ("offset=0".to_string(), json_response(&first).into()),
            ("offset=2".to_string(), json_response(&second).into()),
        ];
        let server = TestServer::routing(&routes, &json_response("{}")).await;
        let client = UnifiClient::new(server.origin(), API_KEY, false).expect("a loopback URL");

        let report = list_collection::<Site>(
            &client,
            "sites",
            None,
            "sites",
            Selection::All,
            &SortPlan::default(),
            OutputFormat::Json,
        )
        .await
        .expect("the controller answered each page");

        assert!(report.notes().is_empty(), "got: {:?}", report.notes());
        let document: Vec<serde_json::Value> =
            serde_json::from_str(report.document().expect("a listing has a document"))
                .expect("the document is a JSON array");
        assert_eq!(document.len(), 3);
    }

    /// A page that leaves items out says so, and the note names `--all`.
    #[tokio::test]
    async fn a_page_says_how_to_see_every_item() {
        let page =
            format!(r#"{{"offset":0,"limit":1,"count":1,"totalCount":100,"data":[{SITE}]}}"#);
        let server = TestServer::replying(&json_response(&page)).await;
        let client = UnifiClient::new(server.origin(), API_KEY, false).expect("a loopback URL");

        let report = list_collection::<Site>(
            &client,
            "sites",
            None,
            "sites",
            Selection::Page {
                limit: 1,
                offset: 0,
            },
            &SortPlan::default(),
            OutputFormat::Table,
        )
        .await
        .expect("the controller answered the page");

        let note = report.notes().first().expect("a short page must say so");
        assert!(note.contains("--all"), "got: {note}");
    }

    /// The flags name a page unless the user gave `--all`.
    #[test]
    fn the_flags_name_a_selection() {
        assert_eq!(Selection::from_flags(25, 0, true), Selection::All);
        assert_eq!(
            Selection::from_flags(5, 10, false),
            Selection::Page {
                limit: 5,
                offset: 10
            }
        );
    }

    /// An empty page draws no table of headings, and a note says why.
    #[tokio::test]
    async fn an_empty_page_draws_no_table_and_says_nothing_was_found() {
        let report = list_empty_page(None, OutputFormat::Table).await;

        assert_eq!(
            report.document(),
            None,
            "a table of headings alone tells a person nothing"
        );
        assert_eq!(report.notes(), ["No sites found."]);
    }

    /// An empty JSON page keeps its envelope, so a program still reads `totalCount`.
    #[tokio::test]
    async fn an_empty_json_page_keeps_its_envelope_and_says_nothing_was_found() {
        let report = list_empty_page(None, OutputFormat::Json).await;

        let document: serde_json::Value =
            serde_json::from_str(report.document().expect("a JSON page has a document"))
                .expect("the document is JSON");
        assert_eq!(document["totalCount"], 0);
        assert_eq!(document["data"], serde_json::json!([]));
        assert_eq!(report.notes(), ["No sites found."]);
    }

    /// An empty page of a filtered request says that nothing matches the filter.
    #[tokio::test]
    async fn an_empty_filtered_page_says_nothing_matches_the_filter() {
        let report = list_empty_page(Some("name.eq('none')"), OutputFormat::Table).await;

        assert_eq!(report.document(), None);
        assert_eq!(report.notes(), ["No sites match the filter."]);
    }

    /// A page past the end of a collection that holds items is not an empty collection.
    #[tokio::test]
    async fn a_page_past_the_end_is_not_an_empty_collection() {
        let past = r#"{"offset":500,"limit":25,"count":0,"totalCount":100,"data":[]}"#;
        let server = TestServer::replying(&json_response(past)).await;
        let client = UnifiClient::new(server.origin(), API_KEY, false).expect("a loopback URL");

        let report = list_collection::<Site>(
            &client,
            "sites",
            None,
            "sites",
            Selection::Page {
                limit: 25,
                offset: 500,
            },
            &SortPlan::default(),
            OutputFormat::Table,
        )
        .await
        .expect("the controller answered the page");

        assert!(report.document().is_some(), "the page keeps its table");
        assert_eq!(report.notes().len(), 1, "got: {:?}", report.notes());
        let note = &report.notes()[0];
        assert!(!note.contains("No sites found."), "got: {note}");
        assert!(note.contains("100"), "got: {note}");
    }

    /// Two pages of one collection of four sites, `d` and `b`, then `c` and
    /// `a`. The first page is also the page that a listing with no `--all`
    /// shows.
    const FIRST_NAMES: [&str; 2] = ["d", "b"];
    /// The second page. See [`FIRST_NAMES`].
    const SECOND_NAMES: [&str; 2] = ["c", "a"];

    /// List a collection of four sites, sorted by name.
    ///
    /// # Returns
    ///
    /// The document and the notes.
    async fn list_by_name(selection: Selection, format: OutputFormat) -> (String, Vec<String>) {
        let page = |offset: usize, names: [&str; 2]| {
            let data = names.map(|name| {
                serde_json::json!({
                    "id": Uuid::from_u128(0), "internalReference": "default", "name": name
                })
            });
            let page = serde_json::json!({
                "offset": offset, "limit": 2, "count": 2, "totalCount": 4, "data": data
            });
            json_response(&page.to_string()).into()
        };
        let routes: Vec<(String, Answer)> = vec![
            ("offset=0".to_string(), page(0, FIRST_NAMES)),
            ("offset=2".to_string(), page(2, SECOND_NAMES)),
        ];
        let server = TestServer::routing(&routes, &json_response("{}")).await;
        let client = UnifiClient::new(server.origin(), API_KEY, false).expect("a loopback URL");
        let sort = flags("name", false).plan().expect("a site has a name");

        let report =
            list_collection::<Site>(&client, "sites", None, "sites", selection, &sort, format)
                .await
                .expect("the controller answered each page");

        let document = report.document().expect("a listing has a document");
        (document.to_string(), report.notes().to_vec())
    }

    /// The names in the `Name` column of a table of sites, in row order.
    fn names_in_table(table: &str) -> Vec<String> {
        table
            .lines()
            .filter(|line| line.contains("default"))
            .filter_map(|line| line.split('│').nth(2))
            .map(|cell| cell.trim().to_string())
            .collect()
    }

    /// The names of a JSON array of sites, in array order.
    fn names_in_json(sites: &serde_json::Value) -> Vec<String> {
        sites
            .as_array()
            .expect("the sites are an array")
            .iter()
            .map(|site| {
                site["name"]
                    .as_str()
                    .expect("a site has a name")
                    .to_string()
            })
            .collect()
    }

    /// The table and the JSON document of a whole collection have the same
    /// order.
    #[tokio::test]
    async fn a_sorted_whole_listing_has_one_order_in_both_formats() {
        let (table, _) = list_by_name(Selection::All, OutputFormat::Table).await;
        let (json, _) = list_by_name(Selection::All, OutputFormat::Json).await;

        let json: serde_json::Value = serde_json::from_str(&json).expect("the document is JSON");
        assert_eq!(
            names_in_table(&table),
            ["a", "b", "c", "d"],
            "got:\n{table}"
        );
        assert_eq!(names_in_json(&json), ["a", "b", "c", "d"], "got:\n{json}");
    }

    /// A sort of one page orders the items of that page. The API gave `d` and
    /// `b`, so `a` is not in the answer, and the note says that the page is not
    /// the whole collection. The JSON document keeps the envelope of the page.
    #[tokio::test]
    async fn a_sorted_page_orders_only_the_items_of_that_page() {
        let page = Selection::Page {
            limit: 2,
            offset: 0,
        };

        let (table, table_notes) = list_by_name(page, OutputFormat::Table).await;
        let (json, json_notes) = list_by_name(page, OutputFormat::Json).await;

        let json: serde_json::Value = serde_json::from_str(&json).expect("the document is JSON");
        assert_eq!(names_in_table(&table), ["b", "d"], "got:\n{table}");
        assert_eq!(names_in_json(&json["data"]), ["b", "d"], "got:\n{json}");
        assert_eq!(json["totalCount"], 4, "got:\n{json}");
        for notes in [table_notes, json_notes] {
            assert!(notes[0].contains("1-2 of 4"), "got: {notes:?}");
        }
    }
}
