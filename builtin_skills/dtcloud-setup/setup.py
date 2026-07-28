#!/usr/bin/env python3
"""dtcloud-setup — DTCloud 环境一键搭建 (跨平台: Linux/macOS/Windows)
用法: python3 setup.py [--force] [--db NAME] [--port PORT]
"""
import os, sys, subprocess, platform, shutil
from pathlib import Path

IS_WIN = platform.system() == 'Windows'
IS_MAC = platform.system() == 'Darwin'
HOME = Path(os.environ.get('USERPROFILE', os.environ.get('HOME', '~')))
FRAMEWORK_DIR = HOME / '.dtcloud-code' / 'dtcloud'
PYTHON = os.environ.get('PYTHON', 'python3' if not IS_WIN else 'python')
GIT_URL = 'https://gitee.com/dtcloud360/dtcloud.git'
GIT_BRANCH = os.environ.get('DTCLOUD_BRANCH', 'DTCloud-5.18')

DB_NAME = os.environ.get('DB_NAME', 'dtcloud_dev')
DB_USER = os.environ.get('DB_USER', 'dtcloud')
DB_PASS = os.environ.get('DB_PASS', 'dtcloud')
FORCE = '--force' in sys.argv

def run(cmd, **kw):
    """Run a shell command, print output, fail on error."""
    print(f'  \033[90m$\033[0m {cmd}')
    if IS_WIN:
        r = subprocess.run(['powershell', '-Command', cmd], **kw)
    else:
        r = subprocess.run(cmd, shell=True, **kw)
    if r.returncode != 0:
        print(f'\033[31m✗ 失败 (exit {r.returncode})\033[0m')
        sys.exit(1)

def venv_python(*args):
    """Return command prefix for venv Python."""
    if IS_WIN:
        return [str(FRAMEWORK_DIR / '.venv' / 'Scripts' / 'python.exe')] + list(args)
    else:
        return [str(FRAMEWORK_DIR / '.venv' / 'bin' / 'python')] + list(args)

def main():
    print('\033[1mDTCloud 环境搭建\033[0m')
    print(f'  系统: {platform.system()} {platform.release()}')
    print(f'  Python: {PYTHON}')

    # 1. 清理
    if FORCE and FRAMEWORK_DIR.exists():
        print('🗑 删除已有框架...')
        shutil.rmtree(FRAMEWORK_DIR)

    # 2. 克隆框架
    if not (FRAMEWORK_DIR / 'dtcloud.py').exists():
        print(f'📦 克隆 DTCloud ({GIT_BRANCH})...')
        if IS_WIN:
            run(f'git clone --depth 1 --branch {GIT_BRANCH} {GIT_URL} {FRAMEWORK_DIR}')
        else:
            for i in range(3):
                r = subprocess.run(['git', 'clone', '--depth', '1', '--branch', GIT_BRANCH,
                                    GIT_URL, str(FRAMEWORK_DIR)], capture_output=True)
                if r.returncode == 0: break
                shutil.rmtree(FRAMEWORK_DIR, ignore_errors=True)

    if not (FRAMEWORK_DIR / 'dtcloud.py').exists():
        print('\033[31m❌ 克隆失败\033[0m'); sys.exit(1)

    # 3. venv
    venv_dir = FRAMEWORK_DIR / '.venv'
    if not venv_dir.exists() or FORCE:
        print('🐍 创建 venv...')
        shutil.rmtree(venv_dir, ignore_errors=True)
        subprocess.run([PYTHON, '-m', 'venv', str(venv_dir)], check=True)

    # 4. 依赖 (修复 cryptography 版本锁)
    print('📦 安装依赖...')
    req = FRAMEWORK_DIR / 'requirements.txt'
    if req.exists():
        content = req.read_text().replace('cryptography==44.0.1', 'cryptography>=44')
        req.write_text(content)
    subprocess.run(venv_python('-m', 'pip', 'install', '-q', '-r', str(req)), check=True)

    # 5. 数据库 (PostgreSQL)
    print(f'🗄 数据库 {DB_NAME}...')
    if IS_WIN:
        pgpass = str(HOME / 'AppData' / 'Roaming' / 'postgresql' / 'pgpass.conf')
        Path(pgpass).parent.mkdir(parents=True, exist_ok=True)
        with open(pgpass, 'a') as f:
            f.write(f'localhost:5432:*:{DB_USER}:{DB_PASS}\n')
        run(f'& "createdb" -U {DB_USER} -h localhost "{DB_NAME}" 2>$null; exit 0')
    else:
        os.environ['PGPASSWORD'] = DB_PASS
        subprocess.run(['createdb', '-U', DB_USER, '-h', 'localhost', DB_NAME],
                       capture_output=True)

    # 6. 验证 import
    print('🔍 import dtcloud...')
    os.chdir(FRAMEWORK_DIR)
    subprocess.run(venv_python('-c',
        'import sys; sys.path.insert(0,"."); import dtcloud; print("✅ import OK")'), check=True)

    # 7. 初始化 base
    print('🏗 init base...')
    subprocess.run(venv_python('dtcloud.py', '-d', DB_NAME,
        '--db_host=localhost', f'--db_user={DB_USER}', f'--db_password={DB_PASS}',
        '--init=base', '--stop-after-init'), check=True)

    print('\033[1;32m✅ DTCloud 环境搭建完成\033[0m')

if __name__ == '__main__':
    main()
