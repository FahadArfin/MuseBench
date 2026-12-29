// The retained Work reader supplies a revision-checked, validated document.
// Project only saved authoring fields. No asset handles or media bytes are opened.
function* sceneLines(nodes, assets, animated) {
  for (const node of nodes) {
    if (node.hidden || (!animated && node.opacity === 0)) continue;
    switch (node.type) {
      case 'text':
        if (node.text) yield node.text;
        break;
      case 'image':
        yield '[Image: ' + (assets.get(node.assetId) || 'unnamed image') + ']';
        break;
      case 'shape':
        yield '[Shape: ' + (node.shape || 'rect') + ']';
        break;
      case 'table':
        yield node.table.columns.join(' | ');
        for (const row of node.table.rows) yield row.join(' | ');
        break;
      case 'chart':
        yield '[Chart: ' + (node.chart.title || node.chart.type) + ']';
        for (const [index, label] of node.chart.labels.entries()) yield label + ': ' + node.chart.values[index];
        break;
    }
  }
}

function seconds(ticks, timebase) {
  return Number((ticks / timebase).toFixed(3)) + ' s';
}

function* creativeLines(document) {
  const {kind, data} = document;
  const assets = new Map(document.assets.map(asset => [asset.id, asset.name]));
  if (kind === 'video') {
    yield data.width + ' × ' + data.height + ' · ' + data.frameRate.numerator + '/' + data.frameRate.denominator + ' fps';
    for (const track of data.tracks) {
      yield 'Track: ' + track.name + (track.muted ? ' (muted)' : '');
      for (const clip of track.clips) {
        const label = clip.text || assets.get(clip.assetId) || clip.kind;
        yield seconds(clip.start, data.timebase) + '–' + seconds(clip.start + clip.duration, data.timebase) + ' · ' + label;
      }
    }
    for (const caption of data.captions) {
      yield 'Caption ' + seconds(caption.start, data.timebase) + '–' + seconds(caption.end, data.timebase) + ': ' + caption.text;
    }
    for (const scene of data.storyboard) {
      yield 'Storyboard: ' + scene.title + ' · ' + seconds(scene.duration, data.timebase);
      yield scene.narration;
      if (scene.caption) yield scene.caption;
    }
    return;
  }

  const [label, surfaces] = kind === 'slides' ? ['Slide', data.slides]
    : kind === 'motion' ? ['Scene', data.scenes] : ['Artboard', data.artboards];
  for (const [index, surface] of surfaces.entries()) {
    if (index) yield '';
    yield label + ' ' + (index + 1) + ': ' + surface.name + (kind === 'slides' && surface.hidden ? ' (hidden)' : '');
    if (kind === 'motion') {
      yield seconds(surface.startTicks, data.timebase) + '–' + seconds(surface.startTicks + surface.durationTicks, data.timebase);
    }
    yield* sceneLines(surface.nodes, assets, kind === 'motion');
    if (kind === 'motion') {
      const visible = new Set(surface.nodes.filter(node => !node.hidden).map(node => node.id));
      for (const track of surface.tracks) {
        if (visible.has(track.nodeId)) yield 'Animation: ' + track.property + ' · ' + track.keyframes.length + (track.keyframes.length === 1 ? ' keyframe' : ' keyframes');
      }
    }
  }
}

const notices = {
  slides: 'Saved slide text and objects. Layout and speaker notes are not shown.',
  design: 'Saved artboards and visible objects in layer order. Graphics are described as text.',
  image: 'Saved artboards and visible objects in layer order. Graphics are described as text.',
  motion: 'Saved scene timing, objects and animation tracks.',
  video: 'Saved timeline, captions and storyboard. This preview does not play media.',
};

// One retained slide, using the same visible scene projection as the library outline.
// Notes are a separate explicit mode, never part of normal visible content.
export function slideWorkPreview(document, index, mode) {
  const slide = document.kind === 'slides' && document.data.slides[index];
  if (!slide || !['content', 'notes'].includes(mode)) throw Error('Slide preview changed.');
  const heading = 'Slide ' + (index + 1) + ': ' + slide.name + (slide.hidden ? ' (hidden)' : '');
  if (mode === 'notes') return {text: [heading, 'Speaker notes:', slide.notes || '(No speaker notes)'].join('\n'), notice: 'Saved speaker notes, shown by request. Slide content and visual layout are not shown.'};
  const assets = new Map(document.assets.map(asset => [asset.id, asset.name]));
  return {text: [heading, ...sceneLines(slide.nodes, assets, false)].join('\n'), notice: notices.slides};
}

export function creativeWorkPreview(document) {
  const notice = notices[document.kind];
  if (typeof notice !== 'string') return {text: null, notice: 'This saved item has no supported text preview.'};
  const lines = [];
  for (const line of creativeLines(document)) lines.push(line);
  return {text: lines.join('\n'), notice};
}

// Older Work items store their last validated artifact directly, without a
// Studio document revision. Keep the saved values and source annotations.
export function legacyWorkPreview(artifact) {
  if (!artifact) return {text: null, notice: 'No readable saved output is available for this Work item.'};
  const lines = [artifact.title];
  if (artifact.summary) lines.push(artifact.summary);
  for (const metric of artifact.metrics) {
    lines.push(metric.label + ': ' + metric.value);
    if (metric.change) lines.push(metric.change);
    if (metric.detail) lines.push(metric.detail);
  }
  for (const chart of artifact.charts) {
    lines.push(chart.title + (chart.unit ? ' (' + chart.unit + ')' : ''));
    for (const [i, label] of chart.labels.entries()) lines.push(label + ': ' + chart.values[i]);
    if (chart.calculation) lines.push(chart.calculation);
    if (chart.source) lines.push('Source: ' + chart.source);
  }
  if (artifact.table) {
    lines.push(artifact.table.columns.join(' | '));
    for (const row of artifact.table.rows) lines.push(row.join(' | '));
  }
  for (const section of artifact.sections) lines.push(section.heading, section.body);
  for (const scene of artifact.scenes) {
    lines.push(scene.title + ' · ' + scene.duration + ' s');
    if (scene.kicker) lines.push(scene.kicker);
    lines.push(scene.body);
  }
  for (const source of artifact.sources) lines.push('Source: ' + source.name, source.detail);
  const text = lines.join('\n');
  return {text, notice: 'Read-only text from the last saved Work output.'};
}
