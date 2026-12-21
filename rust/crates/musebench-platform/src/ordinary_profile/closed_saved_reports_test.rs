fn verify_saved_report_pages(
    profile: Arc<OrdinaryProfile>,
    project: &str,
    task: &str,
    run: &str,
    flavor: &str,
    revision: Option<&str>,
) {
    use super::super::closed_code_composer::{
        OrdinarySavedReports as Reports, SavedReportContent as Content, SavedReportPage as Page,
        SavedReportRequest as Request, SavedReportView as View,
    };
    use std::time::{Duration, Instant};
    let read = |request| {
        Reports::read(
            profile.clone(),
            project,
            task,
            &request,
            Instant::now() + Duration::from_secs(8),
        )
    };
    let Page::Runs { items, .. } = read(Request::Runs { page: 0 }).unwrap() else {
        panic!("run list")
    };
    assert!(items.iter().any(|item| item.id == run));
    let files = |id: &str| Request::Files {
        run: id.to_owned(),
        page: 0,
    };
    assert!(read(files("absent-run")).is_err());
    let Page::Files { items, status, .. } = read(files(run)).unwrap() else {
        panic!("files")
    };
    if flavor == "damaged" {
        assert!(items.is_empty());
        assert!(status.contains("after-snapshot"));
        return;
    }
    let revision = revision.unwrap();
    assert_eq!(
        items
            .iter()
            .map(|item| item.path.as_str())
            .collect::<Vec<_>>(),
        [
            "binary.bin",
            "created.txt",
            "edit.txt",
            "large.txt",
            "remove.txt"
        ]
    );
    let file = |path: &str, view, page| Request::File {
        run: run.into(),
        revision: revision.into(),
        path: path.into(),
        view,
        page,
    };
    let contents = |path, view, page| match read(file(path, view, page)).unwrap() {
        Page::File { content, .. } => content,
        _ => panic!("file"),
    };
    match contents("edit.txt", View::Changes, 0) {
        Content::Comparison { before, after } => {
            assert_eq!(before, "head\nold\nend\n");
            assert_eq!(after, "head\nnew line\nend\n");
        }
        _ => panic!("inline diff"),
    }
    match contents("created.txt", View::Before, 0) {
        Content::Message(msg) => assert!(msg.contains("no file")),
        _ => panic!("absent preimage"),
    }
    match contents("remove.txt", View::Before, 0) {
        Content::TextPage { text, .. } => assert_eq!(text, "Gone after dispatch\n"),
        _ => panic!("deleted preimage"),
    }
    match contents("large.txt", View::After, 1) {
        Content::TextPage { text, pages } => {
            assert_eq!(pages, 37);
            assert_eq!(text, "b".repeat(3600));
        }
        _ => panic!("paged object"),
    }
    match contents("binary.bin", View::After, 0) {
        Content::Message(msg) => assert!(msg.contains("binary")),
        _ => panic!("binary report"),
    }
    assert!(read(file("large.txt", View::After, 40)).is_err());
    assert!(read(file("keeper.txt", View::After, 0)).is_err());
    assert!(
        read(Request::File {
            run: run.into(),
            revision: "0".repeat(64),
            path: "edit.txt".into(),
            view: View::Changes,
            page: 0
        })
        .is_err()
    );
}
