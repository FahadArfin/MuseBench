import { updateBlocked } from '../../electron/app-updates.mjs';
const cases = [ {}, {busy:true}, {status:'running'}, {status:'idle'},
 {tasks:[{runtimeBusy:true}]}, {tasks:[{runtimeStatus:'connecting'}]},
 {runtime:{pending:true}}, {runtime:{cleanup:'unconfirmed'}},
 {runtime:{childrenBusy:true}}, {runtime:{operationBusy:true}},
 {task:{check:{status:'running'}}}, {task:{validationRun:{status:'running'}}},
 {task:{goal:{driver:{armed:true}}}}, {runtime:{cleanup:'confirmed',status:'idle'}} ];
console.log(JSON.stringify(cases.map(state => ({state, blocked:updateBlocked(state)}))));
