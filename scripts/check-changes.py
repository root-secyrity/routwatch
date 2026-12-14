"""Select checks from the repository root. No caller-supplied level."""
import argparse
import os
from pathlib import Path
import re
import subprocess
import sys
from urllib.parse import unquote, urlsplit

DOC = re.compile(r'(?:README|CONTRIBUTING|CHANGELOG|SECURITY|CODE_OF_CONDUCT)\.md|docs/[\w-]+\.md|docs/(?:diagrams|screenshots)/README\.md')
IMAGE = re.compile(r'docs/(?:diagrams/[\w.-]+\.(?:png|html)|screenshots/(?:more/)?[\w.-]+\.(?:gif|png))')
TARGET = {
    'docs/contracts.md': 'contracts', '.prowl/config.toml': 'tools',
    'packaging/PKGBUILD': 'recipe', 'packaging/PKGBUILD.release': 'recipe',
    'scripts/publish.sh': 'recipe', 'scripts/build-assets.sh': 'assets',
    'packaging/musl-build.sh': 'musl',
}


def git(*args):
    return subprocess.check_output(['git', *args])


def files(*args):
    return set(os.fsdecode(git(*args)).split('\0')) - {''}


def changes(ci):
    base = os.environ.get('CHANGE_BASE', '') if ci else 'origin/main'
    if ci and not re.fullmatch('[0-9a-f]{40}', base):
        base = ''
    try:
        ancestor = git('merge-base', base, 'HEAD').decode().strip() if base else ''
    except subprocess.CalledProcessError:
        ancestor = ''
    if not ci:
        base = ancestor
    diff = ('diff', '--name-only', '-z', '--no-renames', '--ignore-submodules=none')
    paths = files(*diff, base, 'HEAD', '--') if ancestor and ancestor == base else set()
    if not ci:
        paths |= files(*diff, '--cached', 'HEAD', '--') | files(*diff, '--')
        paths |= files('ls-files', '--others', '--exclude-standard', '-z')
    return paths, not ancestor or ancestor != base or (ci and not paths)


def select(paths, uncertain):
    targets = {TARGET[p] for p in paths if p in TARGET}
    unknown = {p for p in paths if p not in TARGET and not DOC.fullmatch(p) and not IMAGE.fullmatch(p)}
    if uncertain or unknown:
        return 'FULL', targets
    if targets:
        return 'TARGETED', targets
    return ('LIGHT' if paths else 'NONE'), targets


def documents(paths):
    # Scan incoming links too: removing an image can break an unchanged page.
    names = files('ls-files', '-z', '*.md') | {p for p in paths if DOC.fullmatch(p)}
    for name in sorted(names):
        page = Path(name)
        if not page.is_file() or page.is_symlink():
            continue
        text = page.read_text(encoding='utf-8')
        if '\u2014' in text:
            sys.exit(f'{name}: disallowed punctuation')
        for link in re.findall(r'\]\(([^\s)]+)', text):
            url = urlsplit(link)
            if not url.scheme and not url.netloc and url.path:
                dest = page.parent / unquote(url.path)
                if not dest.resolve().is_relative_to(Path.cwd()) or not dest.exists():
                    sys.exit(f'{name}: broken local link: {link}')
    for p in paths:
        if IMAGE.fullmatch(p) and Path(p).exists() and not Path(p).stat().st_size:
            sys.exit(f'{p}: empty asset')


def run(*args, **kwargs):
    print('+', *args, flush=True)
    subprocess.run(args, check=True, **kwargs)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument('--list', action='store_true', help='report only')
    mode.add_argument('--ci', action='store_true', help='export the decision for workflow steps')
    args = parser.parse_args()
    if git('rev-parse', '--show-prefix').strip():
        sys.exit('Run from the repository root')
    paths, uncertain = changes(args.ci)
    level, targets = select(paths, uncertain)
    print('Classification:', level, 'targets:', sorted(targets), flush=True)
    print('Uncertain base or empty CI diff' if uncertain else 'Changed paths:', sorted(paths), flush=True)
    if args.list or level == 'NONE':
        return
    if args.ci:
        with open(os.environ['GITHUB_OUTPUT'], 'a') as out:
            print('level=' + level, file=out)
            print('assets=' + str(level == 'FULL' or 'assets' in targets).lower(), file=out)
    if level != 'FULL':
        print('SKIPPED: full Rust suite and distro builds:', level, flush=True)
    documents(paths)
    if 'tools' in targets:
        import tomllib
        tomllib.loads(Path('.prowl/config.toml').read_text())
    for path in sorted(paths):
        if path in TARGET and TARGET[path] in ('recipe', 'assets', 'musl'):
            run('bash', '-n', path)
    if not args.ci and any(p.startswith(('scripts/', 'packaging/')) for p in paths):
        run('makepkg', '--printsrcinfo', cwd='packaging')
        run('bash', 'scripts/publish.sh', 'check')
    if level != 'FULL' and 'contracts' in targets:
        run('cargo', 'test', '--locked', '--lib', 'contracts::')
    if level == 'FULL' and not args.ci:
        run(sys.executable, 'scripts/test-changes.py')
        run('cargo', 'fmt', '--all', '--check')
        run('cargo', 'clippy', '--all-targets', '--locked', '--', '-D', 'warnings')
        run('cargo', 'test', '--locked')
        run('cargo', 'build', '--release', '--locked')


if __name__ == '__main__':
    main()
