// Verify frontend routes to the production Rust XLSX writer, then exercise its real artifact tests.
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import {fileURLToPath} from 'node:url';
import {join} from 'node:path';
import {spawnSync} from 'node:child_process';

const root=fileURLToPath(new URL('../../',import.meta.url));
const [resultTable,exportDialog]=await Promise.all([
 readFile(join(root,'src/components/SqlEditor/ResultTable.tsx'),'utf8'),
 readFile(join(root,'src/components/SqlEditor/ExportDialog.tsx'),'utf8'),
]);

for(const [name,source] of [['ResultTable',resultTable],['ExportDialog',exportDialog]]){
 assert.match(source,/begin_cached_xlsx_export/,`${name} must use the native XLSX writer`);
 assert.match(source,/append_cached_xlsx_export/,`${name} must append rows incrementally`);
 assert.match(source,/finish_cached_xlsx_export/,`${name} must finalize the native workbook`);
 assert.match(source,/boundedRowBatches/,`${name} must bound IPC row batches`);
 assert.match(source,/row\.map\(value => value \?\? ''\)/,`${name} must preserve the existing null-to-empty mapping`);
}
assert.match(exportDialog,/begin_cached_xlsx_multi_export/,'multi-result XLSX must use the native multi-sheet writer');
assert.match(exportDialog,/append_cached_xlsx_sheet/,'each multi-result sheet must be started through native IPC');

const cargo=spawnSync('cargo',[
 'test','--manifest-path',join(root,'src-tauri/Cargo.toml'),'--lib','xlsx_',
],{cwd:root,encoding:'utf8'});
assert.equal(cargo.status,0,`${cargo.stdout}\n${cargo.stderr}`);
const resultLine=`${cargo.stdout}\n${cargo.stderr}`.match(/test result: .+/)?.[0]??'Rust XLSX regression tests passed';
console.log(JSON.stringify({passed:true,frontendRoutes:2,multiSheetRoute:true,rustTests:resultLine.trim(),scope:'production Rust XLSX writer; generated OOXML, compression, row integrity, and bounded worksheet output'}));
