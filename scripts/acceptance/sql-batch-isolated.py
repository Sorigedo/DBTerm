#!/usr/bin/env python3
"""Frontend splitter + real native CLI; NOT a Tauri IPC/RSS integration test.
Only creates temporary loopback instances; removes processes, data and logs.
Requires locally installed MySQL 8.4 and PostgreSQL 17 binaries.
"""
import json
from pathlib import Path
import shutil
import socket
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parents[2]
MYSQL = Path('/opt/homebrew/opt/mysql@8.4/bin')
PG = Path('/opt/homebrew/opt/postgresql@17/bin')

def run(command, sql=None, timeout=90):
    return subprocess.run([str(x) for x in command], input=sql, text=True, capture_output=True, check=True, timeout=timeout).stdout.strip()

def port():
    with socket.socket() as listener:
        listener.bind(('127.0.0.1', 0))
        return listener.getsockname()[1]

def split(sql, dialect):
    script = "import {splitSqlStatements} from './src/components/SqlEditor/sqlSplit.ts';let s='';for await(const c of process.stdin)s+=c;console.log(JSON.stringify(splitSqlStatements(s,process.argv[1])));"
    output = subprocess.run(['node', '--experimental-strip-types', '--input-type=module', '-e', script, dialect], input=sql, cwd=ROOT, text=True, capture_output=True, check=True, timeout=20)
    return json.loads(output.stdout)

def main():
    for executable in [MYSQL / 'mysqld', MYSQL / 'mysql', PG / 'initdb', PG / 'postgres', PG / 'psql']:
        if not executable.is_file():
            raise RuntimeError(f'required executable missing: {executable}')
    fixture = Path(tempfile.mkdtemp(prefix='dbterm-sql-audit-'))
    processes = []
    receipt = {'scope': 'frontend splitter + native CLI; no Tauri IPC or desktop RSS', 'tests': [], 'fixture': str(fixture)}
    log = (fixture / 'services.log').open('w')
    mysql_port, pg_port = port(), port()
    while pg_port == mysql_port:
        pg_port = port()
    try:
        subprocess.run([str(MYSQL / 'mysqld'), '--no-defaults', '--initialize-insecure', f'--datadir={fixture / "mysql"}'], stdout=log, stderr=log, check=True, timeout=90)
        mysql = subprocess.Popen([str(MYSQL / 'mysqld'), '--no-defaults', f'--datadir={fixture / "mysql"}', '--bind-address=127.0.0.1', f'--port={mysql_port}', f'--socket={fixture / "mysql.sock"}', f'--pid-file={fixture / "mysql.pid"}', '--mysqlx=0', '--innodb-buffer-pool-size=32M', '--max-connections=12', '--performance-schema=OFF'], stdout=log, stderr=log)
        processes.append(mysql)
        mysql_cli = [MYSQL / 'mysql', '--no-defaults', '--protocol=TCP', '-h127.0.0.1', f'-P{mysql_port}', '-uroot', '--batch', '--skip-column-names']
        for _ in range(200):
            if mysql.poll() is not None:
                raise RuntimeError('temporary MySQL exited')
            try:
                if run(mysql_cli, 'SELECT 1;', timeout=2) == '1':
                    break
            except (subprocess.SubprocessError, OSError):
                time.sleep(0.1)
        else:
            raise RuntimeError('temporary MySQL startup timeout')
        subprocess.run([str(PG / 'initdb'), '-D', str(fixture / 'postgres'), '-U', 'postgres', '--auth=trust', '--no-locale', '--encoding=UTF8'], stdout=log, stderr=log, check=True, timeout=60)
        pg = subprocess.Popen([str(PG / 'postgres'), '-D', str(fixture / 'postgres'), '-h', '127.0.0.1', '-p', str(pg_port), '-k', str(fixture), '-c', 'shared_buffers=16MB', '-c', 'max_connections=12'], stdout=log, stderr=log)
        processes.append(pg)
        pg_cli = [PG / 'psql', '-X', '-h127.0.0.1', f'-p{pg_port}', '-Upostgres', '-dpostgres', '-Atq', '-v', 'ON_ERROR_STOP=1']
        for _ in range(200):
            if pg.poll() is not None:
                raise RuntimeError('temporary PostgreSQL exited')
            try:
                if run(pg_cli, 'SELECT 1;', timeout=2) == '1':
                    break
            except (subprocess.SubprocessError, OSError):
                time.sleep(0.1)
        else:
            raise RuntimeError('temporary PostgreSQL startup timeout')
        receipt['versions'] = {'mysql': run(mysql_cli, 'SELECT VERSION();'), 'postgres': run(pg_cli, 'SHOW server_version;')}
        def execute(sql, dialect):
            statements = split(sql, dialect)
            payload = ('DELIMITER //\n' + '\n'.join(s + '//' for s in statements) + '\n') if dialect == 'mysql' else ';\n'.join(statements) + ';\n'
            return run(mysql_cli if dialect == 'mysql' else pg_cli, payload), len(statements)
        mysql_script = """CREATE DATABASE audit; USE audit;
CREATE TABLE baseline (id INT PRIMARY KEY);
START TRANSACTION; INSERT INTO baseline VALUES (1); ROLLBACK;
SET @n = 7; SET @sql = 'SELECT @n'; PREPARE stmt FROM @sql; EXECUTE stmt; DEALLOCATE PREPARE stmt;
DELIMITER $$
CREATE PROCEDURE p() BEGIN SELECT 11; SELECT 12; END$$
DELIMITER ;
CALL p(); SELECT COUNT(*) FROM baseline;
"""
        output, count = execute(mysql_script, 'mysql')
        assert output.splitlines() == ['7', '11', '12', '0'], output
        receipt['tests'].append({'name': 'MySQL variables/prepared/routine/rollback', 'statements': count, 'pass': True})
        output, count = execute('DO $$ BEGIN PERFORM 1; PERFORM 2; END $$; SELECT $tag$a;b$tag$;', 'postgres')
        assert output == 'a;b', output
        receipt['tests'].append({'name': 'PostgreSQL dollar quoted block/string', 'statements': count, 'pass': True})
        for dialect in ['mysql', 'postgres']:
            for size in [5000, 10000]:
                prefix = 'USE audit;' if dialect == 'mysql' else ''
                sql = prefix + 'DROP TABLE IF EXISTS batch_audit; CREATE TABLE batch_audit (id INT PRIMARY KEY); BEGIN;\n'
                sql += '\n'.join(f'INSERT INTO batch_audit VALUES ({i});' for i in range(size))
                sql += '\nCOMMIT; SELECT COUNT(*) FROM batch_audit;'
                started = time.monotonic()
                output, count = execute(sql, dialect)
                assert output == str(size), output
                receipt['tests'].append({'name': f'{dialect} {size} INSERTs', 'statements': count, 'rows': size, 'elapsed_seconds': round(time.monotonic() - started, 3), 'pass': True})
    except Exception:
        log.flush()
        print((fixture / 'services.log').read_text()[-6000:])
        raise
    finally:
        for process in reversed(processes):
            if process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=20)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait(timeout=10)
        log.close()
        receipt['all_processes_stopped'] = all(p.poll() is not None for p in processes)
        shutil.rmtree(fixture)
        receipt['temporary_directory_removed'] = not fixture.exists()
        print(json.dumps(receipt, ensure_ascii=False, indent=2))

if __name__ == '__main__':
    main()
