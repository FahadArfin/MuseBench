export function supportsSavedRender(kind, format) {
  switch (format) {
    case 'mp4': return kind === 'video' || kind === 'motion';
    case 'gif': return kind === 'motion';
    case 'pdf': return ['document', 'slides', 'design', 'image'].includes(kind);
    case 'png': case 'jpeg': case 'webp': return kind === 'design' || kind === 'image';
    default: return false;
  }
}

export function referencesRenderAsset(document, asset) {
  if (document.kind === 'video') {
    return document.data.tracks.some(track => track.clips.some(clip =>
      clip.assetId === asset.id && ['image', 'audio', 'video'].includes(clip.kind)
      && asset.mediaType.startsWith(clip.kind + '/')));
  }
  if (!asset.mediaType.startsWith('image/')) return false;
  const usesImage = node => node.type === 'image' && node.assetId === asset.id;
  switch (document.kind) {
    case 'document': return document.data.blocks.some(usesImage);
    case 'motion': return document.data.scenes.some(scene => scene.nodes.some(usesImage));
    case 'slides': return document.data.slides.some(slide => slide.nodes.some(usesImage));
    case 'design':
    case 'image': return document.data.artboards.some(board => board.nodes.some(usesImage));
    default: return false;
  }
}
