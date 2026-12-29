// Source-private CPU decoder. Called only after Work's header/byte admission;
// no filesystem, URL, renderer bridge or provider access is accepted here.
import {Image,createCanvas} from '@napi-rs/canvas';
import {WORK_ASSET_LIMITS} from '../shared/work-limits.mjs';

function withoutExif(buffer){
  const parts=[buffer.subarray(0,2)];let offset=2;
  while(offset+4<=buffer.length){
    const start=offset;if(buffer[offset++]!==255)throw Error('Malformed raster JPEG.');
    while(buffer[offset]===255)offset++;const marker=buffer[offset++];
    if(marker===0xda||marker===0xd9){parts.push(buffer.subarray(start));return Buffer.concat(parts);}
    if(marker===1||marker>=0xd0&&marker<=0xd7){parts.push(buffer.subarray(start,offset));continue;}
    if(offset+2>buffer.length)throw Error('Malformed raster JPEG.');
    const length=buffer.readUInt16BE(offset);if(length<2||offset+length>buffer.length)throw Error('Malformed raster JPEG.');
    if(!(marker===0xe1&&buffer.toString('ascii',offset+2,offset+8)==='Exif\0\0'))parts.push(buffer.subarray(start,offset+length));
    offset+=length;
  }
  throw Error('Incomplete raster JPEG.');
}
export async function decodeNativeWorkRaster({buffer,mediaType,width,height,encodedWidth=width,encodedHeight=height,orientation=1,maxThumbnailSize=256}){
  const validDimension=n=>Number.isSafeInteger(n)&&n>0&&n<=WORK_ASSET_LIMITS.maxDimension;
  if(!Buffer.isBuffer(buffer)||!buffer.length||buffer.length>WORK_ASSET_LIMITS.maxFileBytes||!['image/png','image/jpeg','image/webp'].includes(mediaType)||![width,height,encodedWidth,encodedHeight].every(validDimension)||width*height>WORK_ASSET_LIMITS.maxPixels||encodedWidth*encodedHeight>WORK_ASSET_LIMITS.maxPixels||!Number.isInteger(orientation)||orientation<1||orientation>8||mediaType!=='image/jpeg'&&orientation!==1||!Number.isSafeInteger(maxThumbnailSize)||maxThumbnailSize<1||maxThumbnailSize>WORK_ASSET_LIMITS.thumbnailSize)throw Error('Unsupported or oversized managed raster.');
  if(width!==(orientation>=5?encodedHeight:encodedWidth)||height!==(orientation>=5?encodedWidth:encodedHeight))throw Error('Raster orientation dimensions mismatch.');
  const image=new Image();let canvas;
  // Strip JPEG EXIF from decoder input, then apply the source-validated transform
  // explicitly. This avoids codec-dependent double orientation, including square
  // images where a dimension comparison alone cannot detect a double transform.
  const input=mediaType==='image/jpeg'?withoutExif(buffer):buffer;
  try{
    try{image.src=input;await image.decode();}catch{throw Error('Native raster decode failed.');}
    if(!image.complete||image.width!==encodedWidth||image.height!==encodedHeight)throw Error('Decoded raster dimensions differ from its validated header.');
    const scale=Math.min(1,maxThumbnailSize/width,maxThumbnailSize/height),tw=Math.max(1,Math.round(width*scale)),th=Math.max(1,Math.round(height*scale));
    canvas=createCanvas(tw,th);const ctx=canvas.getContext('2d');ctx.scale(tw/width,th/height);
    const transforms=[[1,0,0,1,0,0],[-1,0,0,1,encodedWidth,0],[-1,0,0,-1,encodedWidth,encodedHeight],[1,0,0,-1,0,encodedHeight],[0,1,1,0,0,0],[0,1,-1,0,encodedHeight,0],[0,-1,-1,0,encodedHeight,encodedWidth],[0,-1,1,0,0,encodedWidth]];
    ctx.transform(...transforms[orientation-1]);ctx.drawImage(image,0,0);
    const thumbnail=canvas.toBuffer('image/png');if(thumbnail.length>2*1024*1024)throw Error('Raster thumbnail budget exceeded.');
    return{width,height,thumbnail};
  }finally{
    if(input!==buffer)input.fill(0);
    if(canvas){canvas.width=1;canvas.height=1;}
  }
}
