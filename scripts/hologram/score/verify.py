from hashlib import sha256
from pathlib import Path
from studio import rate,root,destination,seconds,measure
from scipy.io import wavfile
import numpy as np
import json

kinds={'skyline','ribbon','deck','columns','stack','ring','heat','beams'}
ranges=dict(tap=(.1,.23),grab=(.17,.35),spin=(1.1,1.2),expand=(.4,.8),collapse=(.4,.8),chart=(.9,1.1),replay=(1.9,2.1),style=(.25,.5),on=(.4,.8))
digest=set()
seams=[]
peaks=[]

def require(ok,*info):
    if not ok:raise ValueError(info)

def checksum(file):
    with file.open('rb') as src:
        h=sha256()
        while block:=src.read(2**20):h.update(block)
        return h.hexdigest()

def sources():
    patches=json.loads((root/'sources.json').read_text())
    require(set(patches)==set(json.loads((root/'timing.json').read_text())),'missing tuning')
    records=json.loads((root/'recordings.json').read_text())
    for patch,row in patches.items():
        file=root/'samples'/(patch+'.wav')
        require(row['repo'] in ('VSCO-2-CE','VCSL') and len(row['sha'])==40 and len(row['blob'])==40,patch)
        require(checksum(file)==row['sha256'],file)
    for take,row in records.items():
        file=root/'field'/take
        require(row['license']=='CC0-1.0' and row['author'] and row['page'].startswith('https://'),take)
        require(checksum(file)==row['sha256'],file)
    print('Verified',len(patches),'instrument samples and',len(records),'field sources')

def check(record,channels,repeating):
    file=destination/record['file']
    fingerprint=checksum(file)
    require(fingerprint not in digest,'duplicate',file)
    digest.add(fingerprint)
    r,pcm=wavfile.read(file,mmap=True)
    expected=(record['frames'],) if channels==1 else (record['frames'],channels)
    require(r==rate==record['rate'] and channels==record['channels'] and pcm.shape==expected and pcm.dtype==np.int16,'format',file)
    x=pcm.astype('f')/32768
    peak=float(np.max(np.abs(x)))
    peaks.append(peak)
    rms=float(np.sqrt((x*x).mean()))
    require(.12<peak<.9 and .041<rms<.135,'level',file,peak,rms)
    if repeating:
        step=np.max(np.abs(x[0]-x[-1]))
        edges=np.stack((x[:8820],x[-8820:]),axis=0)
        slope=np.sqrt(np.mean(np.diff(edges,axis=1)**2))
        seams.append(float(step/slope))
        require(slope>0 and step<5*slope,'seam',file,step,slope)
    else:
        require(pcm[0]==0 and pcm[-1]==0,'unfaded',file)
    return x

def song(name,row):
    x=check(row,2,True)
    duration=len(x)/rate
    beats=row['tempi']
    require(len(beats)>=32 and len(set(beats))>5 and row['meter'] in (2,3,4,6),'tempo',name)
    require(96<duration<150 and seconds(sum(60*row['meter']/v for v in beats))==len(x),'form',name,duration)
    stereo=np.std(x[:,0]-x[:,1])/np.std(x[:,0]+x[:,1])
    loud=measure(x.T)
    whole=x[:int(duration)*rate].reshape(int(duration),rate,2)
    power=np.sqrt(np.mean(whole*whole,axis=(1,2)))
    require(np.min(power)>.005 and np.std(power)>.005,'dynamics',name)
    require(-18.5<loud<-17.5 and .064<stereo<.99,'mix',name,loud,stereo)
    print('%-8s %7.3fs  %2d bars  %.2f LUFS  side/mid %.3f  %s'%(name,duration,len(beats),loud,stereo,row['title']))

def main():
    sources()
    m=json.loads((destination/'manifest.json').read_text())
    require(set(m['music'])==set(m['cues'])==kinds,'worlds')
    require(len(m['samples'])==57 and {v['kind'] for v in m['samples'].values()}==kinds,'field inventory')
    require(len({v['title'] for v in m['music'].values()})==len(kinds),'titles')
    for name in sorted(kinds):
        song(name,m['music'][name])
        require(m['cues'][name].keys()==ranges.keys(),'gestures',name)
        for ident,row in m['cues'][name].items():
            x=check(row,1,False)
            lo,hi=ranges[ident]
            require(lo<len(x)/rate<hi and np.max(np.abs(x[:seconds(.021)]))>.012,'gesture',name,ident)
    for name,row in m['samples'].items():
        check(row,1,row['loop'])
    require(len(list(destination.glob('*/*.wav')))==len(digest),'unindexed files')
    print(len(digest),'distinct masters, peak %.3f, %d loop seams, max step %.3f times local RMS slope'%(max(peaks),len(seams),max(seams)))

if __name__=='__main__':main()
