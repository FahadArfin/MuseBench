use super::*;
use musebench_core::work::creative_edit::image_placement::{Place, Target};

pub(super) fn placement_controls(
    mut row: Stateful<Div>,
    asset: &WorkAssetRow,
    doc: &WorkDocumentRead,
    selected: Option<&str>,
    busy: bool,
    cx: &mut Context<OrdinaryStartupView>,
) -> Stateful<Div> {
    let mut targets = Vec::new();
    for surface in &doc.insert_targets {
        targets.push((
            Target::Scene(surface.id.clone()),
            format!("Add {} to {}", asset.name, surface.name),
        ));
    }
    if let Some(document) = &doc.controls.document {
        let block = document
            .blocks
            .iter()
            .find(|b| Some(b.id.as_str()) == selected);
        if asset.insert_first_document_image {
            let label = block.map_or_else(
                || format!("Insert {} at end of document", asset.name),
                |b| format!("Insert {} after {}", asset.name, b.label),
            );
            targets.push((Target::DocumentAfter(block.map(|b| b.id.clone())), label));
        }
        if let Some(block) = block.filter(|b| b.kind == "image") {
            targets.push((
                Target::ChangeBlock(block.id.clone()),
                format!("Use {} in selected image block", asset.name),
            ));
        }
    }
    for (i, (target, label)) in targets.into_iter().enumerate() {
        let placement = Place {
            asset: asset.id.clone(),
            hash: asset.hash.clone(),
            target,
        };
        row = row.child(
            Button::new(SharedString::from(format!("work.place.{}.{}", asset.id, i)))
                .label(label)
                .on_activate(
                    busy,
                    cx.listener(move |v, _, _, cx| {
                        v.work.apply_direct(
                            v.saved.inputs.work_package(),
                            editing::DirectEdit::PlaceImage(placement.clone()),
                            "Image placed",
                            cx,
                        );
                    }),
                ),
        );
    }
    row
}
