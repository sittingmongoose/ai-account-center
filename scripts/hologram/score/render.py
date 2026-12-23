from hashlib import sha256,sha1
from pathlib import Path
from tempfile import TemporaryDirectory
from urllib.parse import quote
import json,os,shutil,subprocess,sys

source=Path(__file__).resolve().parent
base=source.parents[2]/'target'/'landscape-score'
catalog=('sources.json','recordings.json','timing.json')
engine=('studio.py','orchestra.py','study.py','foley.py','tactile.py','verify.py')
pieces=('skyline','ribbon','columns','deck','ring','stack','beams','heat')
sound=('city','alpine','prairie','alley','volcano','canyon','harbor','coast')
jobs=tuple(song+'.py' for song in pieces)+('gestures.py',)+tuple(name+'_sound.py' for name in sound)
env={**os.environ,'OPENBLAS_NUM_THREADS':'1','OMP_NUM_THREADS':'1','MKL_NUM_THREADS':'1','PYTHONDONTWRITEBYTECODE':'1'}

def fingerprint(path):
    with path.open('rb') as src:
        h=sha256()
        while block:=src.read(2**20):h.update(block)
        return h.hexdigest()

def ensure(path,url,row,download):
    if not path.exists():
        if not download:raise FileNotFoundError(f'{path} missing. Use --fetch to download inputs.')
        path.parent.mkdir(exist_ok=True)
        tmp=path.with_suffix('.download')
        try:
            subprocess.run(['curl','-fsSL','--retry','2','--max-time','600',url,'-o',str(tmp)],check=True)
            if fingerprint(tmp)!=row['sha256']:raise ValueError(url)
            tmp.replace(path)
        finally:
            tmp.unlink(missing_ok=True)
    if fingerprint(path)!=row['sha256']:raise ValueError(path)
    if 'blob' in row:
        data=path.read_bytes()
        digest=sha1(b'blob '+str(len(data)).encode()+b'\0'+data).hexdigest()
        if digest!=row['blob']:raise ValueError(path)

def inputs(download):
    for note,row in json.loads((base/'sources.json').read_text()).items():
        url='https://raw.githubusercontent.com/sgossner/{repo}/{sha}/'.format(**row)+quote(row['path'])
        ensure(base/'samples'/(note+'.wav'),url,row,download)
    for file,row in json.loads((base/'recordings.json').read_text()).items():
        ensure(base/'field'/file,row['url'],row,download)

def render(folder,selected):
    for job in selected:
        subprocess.run([sys.executable,job],cwd=folder,env=env,check=True)

def compare(selected):
    with TemporaryDirectory(dir=base) as tmp:
        folder=Path(tmp)
        for path in catalog+engine+jobs:
            shutil.copyfile(base/path,folder/path)
        for bank in ('field','samples'):
            (folder/bank).symlink_to(base/bank,target_is_directory=True)
        render(folder,selected)
        files=list((folder/'audio').glob('*/*.wav'))
        if not files:raise ValueError('no rendered outputs')
        for path in files:
            key=path.relative_to(folder)
            if fingerprint(path)!=fingerprint(base/key):raise ValueError(key)
        if tuple(selected)==jobs:
            for key in ('audio/manifest.json',):
                if json.loads((folder/key).read_text())!=json.loads((base/key).read_text()):raise ValueError(key)
            render(folder,['verify.py'])
        print('Identical masters:',len(files))

if __name__=='__main__':
    args=sys.argv[1:]
    if any(x not in jobs+('--compare','--fetch') for x in args):
        raise SystemExit('Usage: python render.py [--fetch] [--compare] [score.py ...]')
    selected=[x for x in args if x in jobs] or jobs
    base.mkdir(parents=True,exist_ok=True)
    for path in catalog+engine+jobs:
        shutil.copyfile(source/path,base/path)
    inputs('--fetch' in args)
    if '--compare' in args:compare(selected)
    else:
        render(base,selected)
        if tuple(selected)==jobs:render(base,['verify.py'])
