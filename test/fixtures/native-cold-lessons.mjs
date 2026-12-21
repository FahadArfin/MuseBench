import assert from 'node:assert/strict';
import path from 'node:path';
import {mkdir,writeFile} from 'node:fs/promises';
import {createController} from '../../src/controller/index.mjs';
import {lessonBlock} from '../../src/shared/project-lessons.mjs';

const [mode,dataDir,projectsDir]=process.argv.slice(2);
const root=path.join(projectsDir,'Lessons');
const app=await createController({dataDir,projectsDir,newProjectsDir:projectsDir,executionPolicy:'ordinary-code-only-v1',schedulePollMs:0});
const dispatch=async a=>{const s=await app.dispatch(a);assert.equal(s.error,null);return s;};
try{
  if(mode==='seed'){
    await mkdir(root);await writeFile(path.join(root,'guide.md'),'original project file');
    await writeFile(path.join(root,'package.json'),JSON.stringify({name:'lessons',scripts:{proof:'node verify.cjs'}}));
    await writeFile(path.join(root,'verify.cjs'),"console.log('Lesson source checked.');\n");
    await dispatch({type:'openProject',path:root});const s=await dispatch({type:'newTask',request:'Review source message 🧭',mode:'manual'});
    const projectId=s.activeProject.id,taskId=s.task.id,messageId=app.readChatHistory({taskId,limit:30}).messages[0].id;
    await dispatch({type:'setProjectInstructions',projectId,text:'Keep this text.'});
    const seeded=await dispatch({type:'proposeLesson',projectId,taskId,messageId,title:'Original lesson',text:'Original saved lesson',applicability:'Original project'});
    await dispatch({type:'decideLesson',projectId,id:seeded.activeProject.lessons[0].id,decision:'accept'});
    console.log(JSON.stringify({projectId,taskId,messageId,root}));
  }else{
    const state=app.getState(),lessons=state.activeProject.lessons,projectId=state.activeProject.id,taskId=state.task.id;
    const project=state.activeProject;
    assert.equal(lessons[0].status,'revoked');assert.equal(lessons[1].sourceTaskId,taskId);assert.equal(lessons[1].revision,state.task.revision);
    assert.equal(lessons[1].text,'Keep files 🧭.');assert.equal(lessons[1].base,'Keep this text.');assert.equal(lessons[0].validation,null);assert.deepEqual(lessons[1].validation,state.task.checkReceipts.at(-1));assert.equal(lessons[1].validation.log.trim(),'Lesson source checked.');
    assert.equal(app.readChatHistory({taskId,messageId:lessons[1].sourceMessageId,limit:1}).messages[0].id,lessons[1].sourceMessageId);
    if(mode==='accepted'){
      assert.equal(lessons[1].status,'accepted');assert.equal(project.instructions,'Keep this text.'+lessonBlock(lessons[1]));
      assert.equal(lessons[2].status,'proposed');
      await dispatch({type:'setProjectInstructions',projectId,text:project.instructions+'\nOriginal change.'});
    }else{
      assert.equal(lessons[1].status,'revoked');assert.equal(lessons[2].status,'rejected');assert.equal(project.instructions,'Keep this text.\nOriginal change.');
    }
    console.log(JSON.stringify({count:lessons.length,statuses:lessons.map(l=>l.status)}));
  }
}finally{await app.close();}

