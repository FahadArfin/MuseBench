import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {readFile} from 'node:fs/promises';
import {spawnSync} from 'node:child_process';
import path from 'node:path';
const {PNG}=createRequire(import.meta.url)('pngjs');
export async function verifyFrames({report,ffmpegPath,kind}){
    const motion=kind==='motion-preview',w=motion?192:640,h=motion?128:640;
    const original=motion?path.join(report,'original.gif'):path.join(report,'original-rendered','reference.mp4');
    const test=motion?[[250,3],[500,6],[750,9]]:[[3750,0],[8750,4],[13750,8]];
    const raw=spawnSync(ffmpegPath,['-v','error','-i',original,'-map','0:v:0','-vf','scale='+w+':'+h+':flags=lanczos','-fps_mode','passthrough','-pix_fmt','rgb24','-f','rawvideo','pipe:1'],{windowsHide:true,timeout:30000,maxBuffer:w*h*3*13});
    assert.equal(raw.status,0,raw.stderr?.toString());assert.equal(raw.stdout.length,12*w*h*3);
    const frames=[];
    for(const [tick,frame] of test){
        const image=PNG.sync.read(await readFile(path.join(report,'preview-'+tick+'.png')));assert.equal(image.width,w);assert.equal(image.height,h);
        let total=0,within=0;const n=w*h;
        for(let i=0;i<n;i++){
            const delta=Math.max(...[0,1,2].map(k=>Math.abs(image.data[4*i+k]-raw.stdout[(frame*n+i)*3+k])));total+=delta;if(delta<=(motion?8:12))within++;assert.equal(image.data[i*4+3],255);
        }
        const mean=total/n,fraction=within/n;
        assert(fraction>=(motion?.99:.965)&&mean<(motion?2:4),'Playhead '+tick+' differs: '+JSON.stringify({fraction,mean}));
        frames.push({tick,frame,pixels:n,fraction,mean});
    }
    return {kind,frames};
}
