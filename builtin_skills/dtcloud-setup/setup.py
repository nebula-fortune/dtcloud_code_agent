#!/usr/bin/env python3
"""dtcloud-setup — DTCloud 环境一键搭建 (跨平台: Linux/macOS/Windows)
用法: python3 setup.py [--force] [--db NAME] [--auto-install]
"""
import os, sys, subprocess, platform, shutil
from pathlib import Path

IS_WIN = platform.system() == 'Windows'
IS_MAC = platform.system() == 'Darwin'
IS_LINUX = platform.system() == 'Linux'
HOME = Path(os.environ.get('USERPROFILE', os.environ.get('HOME', '~')))
FRAMEWORK_DIR = HOME / '.dtcloud-code' / 'dtcloud'
PYTHON = os.environ.get('PYTHON', 'python3' if not IS_WIN else 'python')
GIT_URL = 'https://gitee.com/dtcloud360/dtcloud.git'
GIT_BRANCH = os.environ.get('DTCLOUD_BRANCH', 'DTCloud-5.18')

DB_NAME = os.environ.get('DB_NAME', 'dtcloud_dev')
DB_USER = os.environ.get('DB_USER', 'dtcloud')
DB_PASS = os.environ.get('DB_PASS', 'dtcloud')
FORCE = '--force' in sys.argv
AUTO_INSTALL = '--auto-install' in sys.argv

def run(cmd, check=True, capture=False, silent=False):
    """Run a shell command."""
    if not silent: print(f'  \033[90m$\033[0m {cmd if isinstance(cmd, str) else " ".join(cmd)}')
    kw = {'capture_output': capture, 'text': True}
    if IS_WIN:
        r = subprocess.run(['powershell', '-Command', cmd] if isinstance(cmd, str) else cmd, **kw)
    else:
        r = subprocess.run(cmd, shell=True, **kw) if isinstance(cmd, str) else subprocess.run(cmd, **kw)
    if check and r.returncode != 0 and not capture:
        print(f'\033[31m✗ 失败 (exit {r.returncode})\033[0m')
        sys.exit(1)
    return r

def venv_python(*args):
    if IS_WIN:
        return [str(FRAMEWORK_DIR / '.venv' / 'Scripts' / 'python.exe')] + list(args)
    return [str(FRAMEWORK_DIR / '.venv' / 'bin' / 'python')] + list(args)

def check_postgresql():
    """Check if PostgreSQL is installed and running."""
    if IS_WIN:
        r = subprocess.run(['where', 'psql'], capture_output=True, text=True)
        if r.returncode != 0: return False, 'not installed'
        r2 = subprocess.run(['pg_isready', '-h', 'localhost'], capture_output=True, text=True)
        return r2.returncode == 0, 'installed' if r2.returncode == 0 else 'not running'
    else:
        if shutil.which('psql') is None: return False, 'not installed'
        r = subprocess.run(['pg_isready', '-h', 'localhost'], capture_output=True, text=True)
        return r.returncode == 0, 'installed' if r.returncode == 0 else 'not running'

def install_postgresql():
    """Install PostgreSQL and start the service."""
    print('\n\033[1;33mPostgreSQL 未安装或未运行。正在安装...\033[0m')
    
    if IS_LINUX:
        # Try to detect the distro
        if shutil.which('apt-get'):
            run('sudo apt-get update -qq', check=False)
            run('sudo apt-get install -y -qq postgresql postgresql-client', check=False)
        elif shutil.which('dnf'):
            run('sudo dnf install -y postgresql-server postgresql', check=False)
            run('sudo postgresql-setup --initdb', check=False)
        elif shutil.which('yum'):
            run('sudo yum install -y postgresql-server postgresql', check=False)
        else:
            print('\033[31m无法自动安装 PostgreSQL，请手动安装\033[0m')
            return False
        run('sudo systemctl start postgresql 2>/dev/null || sudo pg_ctlcluster 16 main start 2>/dev/null || true', check=False)
        run('sudo systemctl enable postgresql 2>/dev/null || true', check=False)
    
    elif IS_MAC:
        if shutil.which('brew'):
            run('brew install postgresql@16', check=False)
            run('brew services start postgresql@16', check=False)
        else:
            print('\033[31m请先安装 Homebrew (https://brew.sh) 然后重试\033[0m')
            return False
    
    elif IS_WIN:
        print('请从 https://www.postgresql.org/download/windows/ 下载安装 PostgreSQL 16')
        print('安装时记住设置的 postgres 用户密码')
        return False
    
    return check_postgresql()[0]

def ensure_postgresql():
    """Ensure PostgreSQL is available, install if needed."""
    ok, status = check_postgresql()
    if ok:
        print(f'\033[32m✅ PostgreSQL 已运行 ({status})\033[0m')
        return True
    
    print(f'\033[33m⚠ PostgreSQL 状态: {status}\033[0m')
    
    if AUTO_INSTALL:
        return install_postgresql()
    
    # Interactive prompt
    answer = input('是否让 DTCloud 编程智能体自动安装 PostgreSQL? [Y/n]: ').strip().lower()
    if answer in ('', 'y', 'yes'):
        return install_postgresql()
    else:
        print('跳过 PostgreSQL 安装。请确保数据库服务可用后重试。')
        return False

def ensure_db_user():
    """Ensure the dtcloud database user exists."""
    if IS_WIN:
        r = subprocess.run(['psql', '-U', 'postgres', '-h', 'localhost', '-c',
            f"SELECT 1 FROM pg_roles WHERE rolname='{DB_USER}'"],
            capture_output=True, text=True)
    else:
        r = subprocess.run(['sudo', '-u', 'postgres', 'psql', '-c',
            f"SELECT 1 FROM pg_roles WHERE rolname='{DB_USER}'"],
            capture_output=True, text=True)
    
    if '1' not in (r.stdout or ''):
        print(f'👤 创建数据库用户 {DB_USER}...')
        create_sql = f"CREATE USER {DB_USER} WITH CREATEDB PASSWORD '{DB_PASS}';"
        if IS_WIN:
            run(f'psql -U postgres -h localhost -c "{create_sql}"', check=False)
        else:
            run(f'sudo -u postgres psql -c "{create_sql}"', check=False)

def main():
    print('\033[1mDTCloud 环境搭建\033[0m')
    print(f'  系统: {platform.system()} {platform.release()}')
    print(f'  Python: {PYTHON}')

    # 0. Ensure PostgreSQL
    if not ensure_postgresql():
        print('\033[31m❌ PostgreSQL 不可用，无法继续\033[0m')
        sys.exit(1)
    ensure_db_user()

    # 1. 清理
    if FORCE and FRAMEWORK_DIR.exists():
        print('🗑 删除已有框架...')
        shutil.rmtree(FRAMEWORK_DIR)

    # 2. 克隆框架
    if not (FRAMEWORK_DIR / 'dtcloud.py').exists():
        print(f'📦 克隆 DTCloud ({GIT_BRANCH})...')
        for i in range(3):
            r = subprocess.run(['git', 'clone', '--depth', '1', '--branch', GIT_BRANCH,
                                GIT_URL, str(FRAMEWORK_DIR)])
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

    # 4. 依赖
    print('📦 安装依赖...')
    req = FRAMEWORK_DIR / 'requirements.txt'
    if req.exists():
        content = req.read_text().replace('cryptography==44.0.1', 'cryptography>=44')
        req.write_text(content)
    subprocess.run(venv_python('-m', 'pip', 'install', '-q', '-r', str(req)), check=True)

    # 补充 requirements.txt 可能遗漏的依赖
    extra_deps = ['pyOpenSSL', 'redis', 'greenlet', 'gevent', 'python-stdnum', 'num2words']
    for dep in extra_deps:
        r = subprocess.run(venv_python('-c', f'import {dep.lower().replace("-","_")}'), capture_output=True)
        if r.returncode != 0:
            print(f'  📦 补充安装 {dep}...')
            subprocess.run(venv_python('-m', 'pip', 'install', '-q', dep), check=False)

    # 5. 数据库
    print(f'🗄 创建数据库 {DB_NAME}...')
    os.environ['PGPASSWORD'] = DB_PASS
    subprocess.run(['createdb', '-U', DB_USER, '-h', 'localhost', DB_NAME], capture_output=True)

    # 6. 验证 import
    print('🔍 import dtcloud...')
    os.chdir(FRAMEWORK_DIR)
    subprocess.run(venv_python('-c',
        'import sys; sys.path.insert(0,"."); import dtcloud; print("✅ import OK")'), check=True)

    # 7. 初始化 base（带重试 — 首次安装偶发连接池超时）
    print('🏗 init base...')
    init_cmd = venv_python('dtcloud.py', '-d', DB_NAME,
        '--db_host=localhost', f'--db_user={DB_USER}', f'--db_password={DB_PASS}',
        '--init=base', '--stop-after-init')
    for attempt in range(3):
        r = subprocess.run(init_cmd, capture_output=True, text=True)
        if r.returncode == 0:
            break
        if attempt < 2:
            print(f'  ⚠️ init 失败 (尝试 {attempt+1}/3)，等待 2 秒后重试...')
            import time; time.sleep(2)
        else:
            print(r.stderr[-500:] if r.stderr else '未知错误')
            raise RuntimeError('init base 失败')

    print('\033[1;32m✅ DTCloud 环境搭建完成\033[0m')

if __name__ == '__main__':
    main()
