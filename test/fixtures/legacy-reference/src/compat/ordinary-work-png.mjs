// Finite CPU raster renderer for original saved Work scene nodes. All inputs come
// from a revision-bound source snapshot and managed, hash-checked image bytes.
// Unsupported scene content is rejected instead of silently omitted.
import {createCanvas,Image,GlobalFonts} from '@napi-rs/canvas';
import {createHash} from 'node:crypto';
import {deflateSync} from 'node:zlib';
import {inspectStaticWebp} from '../../electron/visual-tools.mjs';
import {validateWorkDocument} from '../shared/work-documents.mjs';
import {sceneBarPercentages,sceneLineChartPoints,sceneNodeStyle} from '../shared/work-scene-render.mjs';
const LIMIT=16_000_000,MAX_OUTPUT=32*1024*1024;
const must=(v,message)=>{if(!v)throw Error(message);};
const color=(s)=>typeof s==='string'&&/^(?:transparent|#[0-9a-f]{3,8}|[a-z]{1,32}|rgba?\([\d\s.,%]+\))$/i.test(s);
function roundMask(ctx,kind,w,h){ctx.beginPath();if(kind==='ellipse')ctx.ellipse(w/2,h/2,w/2,h/2,0,0,2*Math.PI);else if(kind==='rounded'){const rx=w*.12,ry=h*.12;ctx.moveTo(rx,0);ctx.lineTo(w-rx,0);ctx.ellipse(w-rx,ry,rx,ry,0,-Math.PI/2,0);ctx.lineTo(w,h-ry);ctx.ellipse(w-rx,h-ry,rx,ry,0,0,Math.PI/2);ctx.lineTo(rx,h);ctx.ellipse(rx,h-ry,rx,ry,0,Math.PI/2,Math.PI);ctx.lineTo(0,ry);ctx.ellipse(rx,ry,rx,ry,0,Math.PI,Math.PI*1.5);ctx.closePath();}else ctx.rect(0,0,w,h);ctx.clip();}
async function renderImage(ctx,node,record,resolveAsset){
 must(record&&['image/png','image/jpeg','image/webp'].includes(record.mediaType),'Raster export requires a saved PNG, JPEG or static WebP image.');
 const asset=await resolveAsset(node.assetId),bytes=asset?.bytes;must(Buffer.isBuffer(bytes)&&bytes.length===record.bytes&&asset.mediaType===record.mediaType&&createHash('sha256').update(bytes).digest('hex')===record.hash,'Original image unavailable.');
 if(record.mediaType==='image/webp'){
  const size=inspectStaticWebp(bytes);
  must(size.width===record.width&&size.height===record.height&&size.width*size.height<=LIMIT,'Unsupported WebP dimensions.');
 }
 const image=new Image();image.src=bytes;await image.decode();must(image.complete&&image.width===record.width&&image.height===record.height,'Image dimensions or orientation are unsupported.');
 const a=node.image||{},c=a.crop||{x:0,y:0,width:1,height:1},sw=c.width*image.width,sh=c.height*image.height;
 const scale=a.fit==='cover'?Math.max(node.width/sw,node.height/sh):Math.min(node.width/sw,node.height/sh),dw=sw*scale,dh=sh*scale;
 ctx.save();roundMask(ctx,a.mask,node.width,node.height);ctx.translate(a.flipX?node.width:0,a.flipY?node.height:0);ctx.scale(a.flipX?-1:1,a.flipY?-1:1);
 ctx.filter=`brightness(${1+(a.brightness||0)}) contrast(${a.contrast??1}) saturate(${a.saturation??1})`;
 ctx.drawImage(image,c.x*image.width,c.y*image.height,sw,sh,(node.width-dw)/2,(node.height-dh)/2,dw,dh);ctx.restore();
}
function renderText(ctx,node,style){
 const text=node.text||'',family=(style.fontFamily||'Arial, sans-serif').split(',')[0].replace(/["']/g,'').trim();
 must(!/[\r\t]/.test(text)&&[...text].every(c=>c.codePointAt(0)<=255)&&GlobalFonts.has(family),'Raster export requires installed-font Latin text.');
 const weight=style.fontWeight||400,italic=style.fontStyle||'normal',size=style.fontSize||32;
 must(['normal','italic'].includes(italic)&&Number.isFinite(size)&&size>0,'Unsupported text style.');
 ctx.font=`${italic} ${weight} ${size}px "${family.replace(/["\\]/g,'')}"`;ctx.textBaseline='alphabetic';ctx.fillStyle=style.color;
 const measure=ctx.measureText('Mg');
 const align=style.textAlign||'left';must(['left','center','right','start','end'].includes(align),'Unsupported text alignment.');
 ctx.textAlign=align==='center'?'center':align==='right'||align==='end'?'right':'left';
 const x=ctx.textAlign==='center'?node.width/2:ctx.textAlign==='right'?node.width:0;
 const ascent=measure.fontBoundingBoxAscent,descent=measure.fontBoundingBoxDescent;must(Number.isFinite(ascent)&&Number.isFinite(descent),'Font metrics unavailable.');
 const lines=[];for(const paragraph of text.split('\n')){let line='';for(const token of paragraph.match(/\s+|\S+/g)||[]){if(line&&ctx.measureText(line+token).width>node.width&&!/^\s+$/.test(token)){lines.push(line);line='';}line+=token;}lines.push(line);}const baseline=(size*1.2-ascent-descent)/2+ascent;for(let i=0;i<lines.length;i++)ctx.fillText(lines[i],x,baseline+i*size*1.2);
}
function renderShape(ctx,node,style){
 const s=node.style||{},shape=node.shape||'rect',fill=s.fill||'#7554e8';must(color(fill)&&(!s.stroke||color(s.stroke)),'Unsupported shape color.');
 if(shape==='line'){ctx.fillStyle=fill;ctx.fillRect(0,0,node.width,node.height);if(s.stroke){const sw=s.strokeWidth||1;ctx.strokeStyle=s.stroke;ctx.lineWidth=sw;ctx.strokeRect(sw/2,sw/2,node.width-sw,node.height-sw);}ctx.fillStyle=s.stroke||s.fill||'#7554e8';ctx.fillRect(0,node.height/2,node.width,s.strokeWidth||2);return;}
 ctx.beginPath();if(shape==='ellipse')ctx.ellipse(node.width/2,node.height/2,node.width/2,node.height/2,0,0,Math.PI*2);else ctx.rect(0,0,node.width,node.height);
 ctx.fillStyle=fill;ctx.fill();if(s.stroke){const sw=s.strokeWidth||1;ctx.lineWidth=sw;ctx.strokeStyle=s.stroke;ctx.beginPath();if(shape==='ellipse')ctx.ellipse(node.width/2,node.height/2,Math.max(0,(node.width-sw)/2),Math.max(0,(node.height-sw)/2),0,0,Math.PI*2);else ctx.rect(sw/2,sw/2,Math.max(0,node.width-sw),Math.max(0,node.height-sw));ctx.stroke();}
}
function chartLabelsSupported(labels, family) {
 return GlobalFonts.has(family) && labels.every(label => [...label].every(c => c.codePointAt(0) >= 32 && c.codePointAt(0) <= 255));
}
function renderBarChart(ctx, node) {
 const {labels, values} = node.chart;
 const gap = 4;
 const width = (node.width - (values.length - 1) * gap) / values.length;
 must(chartLabelsSupported(labels, 'Arial') && width > 0, 'Bar chart export requires installed Arial and single-line Latin labels.');
 ctx.font = '12px Arial';
 ctx.textAlign = 'left'; ctx.textBaseline = 'alphabetic';
 // Ordinary scene bars use flex:1 with the browser's default min-content width.
 // Wrapping or forced column expansion requires the full Work renderer.
 must(labels.every((label,i) => ctx.measureText(label).width <= width && ctx.measureText(String(values[i])).width <= width), 'Use scene export for a bar chart with wrapped labels or values.');
 const metrics = ctx.measureText('Mg');
 const ascent = metrics.fontBoundingBoxAscent, lineHeight = ascent + metrics.fontBoundingBoxDescent;
 must(Number.isFinite(ascent) && Number.isFinite(lineHeight) && lineHeight > 0, 'Chart font metrics unavailable.');
 const baseline = node.height * 0.9;
 const heights = sceneBarPercentages(values);
 for (const [index, percentage] of heights.entries()) {
  const x = index * (width + gap), h = baseline * percentage / 100, top = baseline - h;
  ctx.fillStyle = '#7554e8'; ctx.fillRect(x, top, width, h);
  ctx.fillStyle = '#111'; ctx.fillText(labels[index], x, top + ascent);
  ctx.fillText(String(values[index]), x, top + ascent + lineHeight);
 }
}
function renderLineChart(ctx, node, style) {
 const {labels, values} = node.chart;
 const family = style.fontFamily.split(',')[0].replace(/["']/g, '').trim();
 must(chartLabelsSupported(labels, family), 'Chart export requires installed-font single-line Latin labels.');
 const stroke = node.style?.fill || '#7554e8';
 must(color(stroke), 'Unsupported chart stroke.');
 // SVG defaults to xMidYMid meet. The parent already applied clipping, opacity and rotation.
 const scale = Math.min(node.width / 300, node.height / 180);
 ctx.translate((node.width - 300 * scale) / 2, (node.height - 180 * scale) / 2);
 ctx.scale(scale, scale);
 ctx.beginPath();
 ctx.moveTo(20, 20); ctx.lineTo(20, 150); ctx.lineTo(280, 150);
 ctx.strokeStyle = '#777'; ctx.lineWidth = 1; ctx.stroke();
 const points = sceneLineChartPoints(values);
 ctx.beginPath();
 ctx.moveTo(points[0].x, points[0].y);
 for (const point of points.slice(1)) ctx.lineTo(point.x, point.y);
 ctx.strokeStyle = stroke; ctx.lineWidth = 3; ctx.stroke();
 ctx.font = `${style.fontStyle} ${style.fontWeight} 10px "${family.replace(/["\\]/g, '')}"`;
 ctx.textAlign = 'center'; ctx.textBaseline = 'alphabetic';
 for (const [index, point] of points.entries()) {
  ctx.beginPath(); ctx.arc(point.x, point.y, 4, 0, Math.PI * 2);
  ctx.fillStyle = '#7554e8'; ctx.fill();
  ctx.fillStyle = '#000'; ctx.fillText(labels[index], point.x, 170);
 }
}
async function drawOrdinaryRaster({document:input,resolveAsset,format='png'},nativeWriter){
 must(['png','jpeg','webp'].includes(format),'Unsupported raster export format.');
 const document=validateWorkDocument(input);must(['image','design'].includes(document.kind),'Raster export requires a saved image or design.');
 const board=document.data.artboards.find(v=>v.id===document.data.activeArtboardId)||document.data.artboards[0];
 const width=Math.round(board.width),height=Math.round(board.height);must(width>0&&height>0&&width*height<=LIMIT,'Raster export exceeds 16 megapixels.');must(color(board.background),'Unsupported artboard background.');
 let canvas=createCanvas(width,height);try{const ctx=canvas.getContext('2d');ctx.clearRect(0,0,width,height);if(format==='jpeg'){ctx.fillStyle='#ffffff';ctx.fillRect(0,0,width,height);}ctx.fillStyle=board.background;ctx.fillRect(0,0,width,height);ctx.scale(width/board.width,height/board.height);
 for(const node of board.nodes){if(node.hidden||node.opacity===0)continue;must(['image','text','shape','chart'].includes(node.type),'This raster exporter cannot render a table.');const style=sceneNodeStyle(node);
 ctx.save();ctx.globalAlpha=node.opacity;ctx.translate(node.x+node.width/2,node.y+node.height/2);ctx.rotate(node.rotation*Math.PI/180);ctx.translate(-node.width/2,-node.height/2);ctx.beginPath();ctx.rect(0,0,node.width,node.height);ctx.clip();
 if(node.type==='image')await renderImage(ctx,node,document.assets.find(a=>a.id===node.assetId),resolveAsset);else if(node.type==='chart'){if(node.chart.type==='line')renderLineChart(ctx,node,style);else renderBarChart(ctx,node);}else if(node.type==='text')renderText(ctx,node,style);else renderShape(ctx,node,style);ctx.restore();}
 const warnings=['Raster export supports PNG, JPEG and static WebP images, simple shapes, line and bar charts, and installed-font Latin text.',...(format==='jpeg'?['JPEG uses quality 92 and an explicit white background; transparency is flattened.']:format==='webp'?['WebP uses quality 90 and preserves alpha transparency.']:[])];
 // Leave headroom for zlib overhead and the size header under the existing
 // 32 MiB transfer. Larger canvases retain the original bounded encoder.
 if(nativeWriter && format!=='webp' && width*height*4 <= MAX_OUTPUT-128*1024){
  const pixels=ctx.getImageData(0,0,width,height).data;
  const header=Buffer.alloc(8);header.writeUInt32BE(width);header.writeUInt32BE(height,4);
  const bytes=Buffer.concat([header,deflateSync(Buffer.from(pixels.buffer,pixels.byteOffset,pixels.byteLength),{level:1})]);
  must(bytes.length<=MAX_OUTPUT,'Raster source exceeds transfer limit.');
  return {bytes,payload:'rgba8-zlib-v1',warnings,width,height};
 }
 const bytes=format==='png'?canvas.toBuffer('image/png'):canvas.toBuffer('image/'+format,format==='jpeg'?92:90);must(bytes.length>0&&bytes.length<=MAX_OUTPUT,'Raster export exceeds output limit.');return{bytes,warnings,width,height};
 }finally{canvas.width=1;canvas.height=1;}}

// Keep the existing PNG entry point and its output behavior.
export const prepareOrdinaryRaster=options=>drawOrdinaryRaster(options,true);
export const buildOrdinaryRaster=options=>drawOrdinaryRaster(options,false);
export const buildOrdinaryPng=options=>buildOrdinaryRaster({...options,format:'png'});
