use musebench_core::work::brands::{BrandBrowse, BrandSnapshot};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

fn store(rows: Vec<Value>) -> Vec<u8> {
    serde_json::to_vec(&json!({"version":1,"kits":rows})).unwrap()
}

#[test]
fn original_saved_kits_keep_unicode_styles_and_fence_pages_and_details() {
    let mut kits: Vec<_> = (0..22)
        .map(|i| json!({"id":format!("kit-{i}"),"name":format!("Kit {i}")}))
        .collect();
    kits[0] = json!({"id":"kit-0","name":"\u{feff}Café 品牌 ","colors":["#abc","#12345678"],
        "fonts":["Noto Sans","微软雅黑","École ٢"],"textStyles":{"heading":{"fontFamily":"微软雅黑","fontSize":31.5,"fontWeight":600,"color":"#abc"}},
        "logos":["private-id"],"logoAssets":[],"logoStorageId":"private-storage"});
    let bytes = store(kits.clone());
    let snapshot = || BrandSnapshot::from_saved(Some(&bytes)).unwrap();
    let mut browse = BrandBrowse::default();
    let read = browse.admit(&json!({"operation":"brands"})).unwrap();
    let first = browse
        .page(read, snapshot(), || Some("cursor".into()))
        .unwrap();
    assert_eq!(first.revision, format!("{:x}", Sha256::digest(&bytes)));
    assert_eq!(first.items.len(), 20);
    assert_eq!(first.items[0].name, "Café 品牌");
    assert_eq!(first.items[0].fonts, ["Noto Sans", "微软雅黑", "École ٢"]);
    assert_eq!(first.items[0].text_styles["heading"].font_size, Some(31.5));
    let hidden = browse
        .admit(&json!({"operation":"brands","revision":first.revision,"id":"kit-21"}))
        .unwrap();
    assert!(browse.page(hidden, snapshot(), || None).is_none());
    let next = json!({"operation":"brands","cursor":"cursor","revision":first.revision});
    let read = browse.admit(&next).unwrap();
    let second = browse.page(read, snapshot(), || None).unwrap();
    assert_eq!(second.items.len(), 2);
    assert!(second.next_cursor.is_none());
    assert!(browse.admit(&next).is_none());
    let detail = json!({"operation":"brands","id":"kit-0","revision":first.revision});
    let read = browse.admit(&detail).unwrap();
    let selected = browse.page(read, snapshot(), || None).unwrap();
    assert_eq!(selected.items, first.items[..1]);
    kits[0]["name"] = json!("Changed");
    let read = browse.admit(&detail).unwrap();
    assert!(
        browse
            .page(
                read,
                BrandSnapshot::from_saved(Some(&store(kits))).unwrap(),
                || None
            )
            .is_none()
    );
}

#[test]
fn invalid_hidden_resources_duplicate_ids_and_invalid_fonts_reject_the_library() {
    let basic = json!({"id":"kit","name":"Kit"});
    for extra in [
        json!({"logoStorageId":"a/b"}),
        json!({"logoAssets":[{"path":"private"}]}),
        json!({"fonts":["Font 😀"]}),
        json!({"textStyles":{"heading":{"color":null}}}),
        json!({"logos":null}),
    ] {
        let mut kit = basic.clone();
        kit.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(BrandSnapshot::from_saved(Some(&store(vec![kit]))).is_none());
    }
    assert!(BrandSnapshot::from_saved(Some(&store(vec![basic.clone(), basic]))).is_none());
    let mut browse = BrandBrowse::default();
    let read = browse.admit(&json!({"operation":"brands"})).unwrap();
    let empty = browse
        .page(read, BrandSnapshot::from_saved(None).unwrap(), || None)
        .unwrap();
    assert_eq!(empty.revision, format!("{:x}", Sha256::digest(b"absent")));
    assert!(empty.items.is_empty());
}
