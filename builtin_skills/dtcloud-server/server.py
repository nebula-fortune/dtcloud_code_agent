#!/usr/bin/env python3
"""dtcloud-server — DTCloud 服务器管理 (跨平台)"""
import os, sys, signal, platform
from pathlib import Path

IS_WIN = platform.system() == 'Windows'
HOME = Path(os.environ.get('USERPROFILE', os.environ.get('HOME', '~')))
FRAMEWORK = HOME / '.dtcloud-code' / 'dtcloud'
PIDFILE = FRAMEWORK / '.dtcloud-server.pid'
LOGFILE = FRAMEWORK / 'dtcloud-server.log'
CMD = sys.argv[1] if len(sys.argv) > 1 else 'start'
PORT = os.environ.get('PORT', '8069')
DB = os.environ.get('DB', 'dtcloud_dev')
ADDONS = os.environ.get('ADDONS', 'addons,addons_ai')

def venv_python(*args):
    if IS_WIN:
        return [str(FRAMEWORK / '.venv' / 'Scripts' / 'python.exe')] + list(args)
    return [str(FRAMEWORK / '.venv' / 'bin' / 'python')] + list(args)

def is_running():
    if not PIDFILE.exists(): return False
    try:
        pid = int(PIDFILE.read_text().strip())
        if IS_WIN:
            import ctypes
            h = ctypes.windll.kernel32.OpenProcess(0x400, False, pid)
            if h: ctypes.windll.kernel32.CloseHandle(h); return True
            return False
        else:
            os.kill(pid, 0); return True
    except: return False

def get_pid():
    return PIDFILE.read_text().strip() if PIDFILE.exists() else None

if CMD == 'start':
    if is_running():
        print(f'⚠ 已在运行 (PID {get_pid()})'); sys.exit(1)
    print(f'🚀 启动 (端口 {PORT})...')
    args = venv_python('dtcloud.py', '-d', DB, '--db_host=localhost',
        '--db_user=dtcloud', '--db_password=dtcloud', f'--addons-path={ADDONS}',
        f'--http-port={PORT}')
    if IS_WIN:
        import subprocess as sp
        p = sp.Popen(args, stdout=open(LOGFILE, 'w'), stderr=sp.STDOUT,
                     creationflags=sp.CREATE_NEW_PROCESS_GROUP)
        PIDFILE.write_text(str(p.pid))
    else:
        pid = os.fork()
        if pid == 0:
            os.setsid()
            with open(LOGFILE, 'w') as f:
                os.dup2(f.fileno(), 1); os.dup2(f.fileno(), 2)
            os.execvp(args[0], args)
        PIDFILE.write_text(str(pid))
    import time; time.sleep(3)
    if is_running(): print(f'✅ 已启动 (PID {get_pid()})')
    else: print(f'❌ 启动失败，日志: {LOGFILE}')

elif CMD == 'stop':
    if not is_running(): print('⚠ 未运行')
    else:
        pid = int(get_pid())
        print(f'🛑 停止 PID {pid}...')
        if IS_WIN: os.system(f'taskkill /PID {pid} /F')
        else: os.kill(pid, signal.SIGTERM)
        PIDFILE.unlink(missing_ok=True)
        print('✅ 已停止')

elif CMD == 'restart':
    os.system(f'{sys.executable} {__file__} stop')
    import time; time.sleep(2)
    os.system(f'{sys.executable} {__file__} start')

elif CMD == 'status':
    if is_running(): print(f'✅ 运行中 PID {get_pid()}')
    else: print('⏸ 未运行')

elif CMD == 'logs':
    if LOGFILE.exists():
        if IS_WIN: os.system(f'type "{LOGFILE}"')
        else: os.system(f'tail -f "{LOGFILE}"')
    else: print('无日志文件')

else:
    print('用法: dtcloud-server {start|stop|restart|status|logs}')
