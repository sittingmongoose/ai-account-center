from pathlib import Path
from scipy.io import wavfile
from scipy import signal
import numpy as np
import json,sys

def read(file,seconds=6.5):
    r,x=wavfile.read(file)
    x=x[:round(seconds*r)]
    if x.dtype.kind=='i':
        x=x.astype('f')/(np.iinfo(x.dtype).max+1.)
    if x.ndim>1: x=x.mean(1)
    return r,x.astype('f')

def inspect(file):
    r,x=read(file)
    pitch=int(file.stem.split('-')[-1])
    avg=len(x)//(r//200)
    a=x[:avg*(r//200)].reshape(avg,-1)
    env=np.sqrt((a*a).mean(1))
    peak=max(env)
    start=next(i*.005 for i,v in enumerate(env) if v>.06*peak)
    attack=next(i*.005 for i,v in enumerate(env) if v>.42*peak)
    end=max(i*.005 for i,v in enumerate(env) if v>.1*peak)
    data=x[int(start*r):int((start+1.65)*r)]
    n=r*4
    mag=np.abs(np.fft.rfft(data*np.hanning(len(data))**.45,n=n))
    peaks=signal.find_peaks(mag[:n//10],distance=64,height=np.max(mag)*.04)[0]
    tops=sorted(peaks,key=lambda i:-mag[i])[:5]
    fundamental=440*2**((pitch-69)/12)
    best=[]
    for i in tops:
        ratio=i/4/fundamental
        nearest=round(ratio)
        if not nearest: continue
        cents=1200*np.log2(ratio/nearest)
        if abs(cents)<75: best.append((cents,mag[i]/nearest**.6))
    correction=sum(a*b for a,b in best)/sum(b for a,b in best) if best else 0
    fundamentalPeak=round(69+12*np.log2(tops[0]/4/440),1) if tops and tops[0] else 0
    print(file.stem,'%4d %4d %4d'%(start*1e3,attack*1e3,end*1e3),'%4d %2.1f'%(correction,fundamentalPeak),','.join(str(round(i/4)) for i in tops[:3]))
    return dict(start=round(start,3),attack=round(attack,3),end=round(end,3),cents=round(float(correction),1))

if __name__=='__main__':
    file=Path('timing.json')
    results=json.loads(file.read_text()) if file.exists() else {}
    for path in sorted(Path('samples').glob('*.wav')):
        if path.stem in results and '--all' not in sys.argv:continue
        results[path.stem]=inspect(path)
    file.write_text(json.dumps(results,indent=2)+'\n')
