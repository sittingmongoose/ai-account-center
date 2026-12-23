from dataclasses import dataclass
from pathlib import Path
from functools import lru_cache
from math import sin,cos,pi,floor,sqrt
import os,random,json,re
import numpy as np
from scipy import signal,ndimage
from scipy.io import wavfile
from study import read

root=Path(__file__).resolve().parent
destination=root/'audio'
rate=44100
tuning=json.loads((root/'timing.json').read_text())
keys={}
for row in tuning:
    part,n=row.rsplit('-',1)
    keys.setdefault(part,[]).append(int(n))

def midi(note):
    if isinstance(note,(float,int)): return note
    a,acc,octave=re.fullmatch('([A-G])([#b]?)([0-8])',note).groups()
    return 'C D EF G A B'.index(a)+12*(int(octave)+1)+(acc=='#')-(acc=='b')

def write(file,x):
    file.parent.mkdir(parents=True,exist_ok=True)
    if not np.isfinite(x).all() or np.max(np.abs(x))>=1:
        raise ValueError(str(file))
    wavfile.write(file,rate,np.round(x*32767).astype('<i2'))

def register(group,name,file,frames,channels,**fields):
    path=destination/'manifest.json'
    data=json.loads(path.read_text()) if path.exists() else dict(music={},samples={},cues={})
    bank=data[group]
    if group=='cues':
        kind,name=name.split('-')
        bank=bank.setdefault(kind,{})
    bank[name]=dict(file=str(file.relative_to(destination)),frames=int(frames),rate=rate,channels=channels,**fields)
    tmp=path.with_suffix('.tmp')
    tmp.write_text(json.dumps(data,indent=2)+'\n')
    tmp.replace(path)

def equalize(x,freq,kind='high',order=2):
    return signal.sosfilt(signal.butter(order,freq,kind,fs=rate,output='sos').astype('f'),x).astype('f')

def normalize(x):
    return x/(1e-12+np.sqrt((x*x).mean()))

def seconds(t):
    return int(round(t*rate))

def axis(n):
    return np.arange(n,dtype='f')/rate

def fade(n):
    return np.sin(np.linspace(0,pi/2,n,dtype='f'))**2

def addloop(dst,x,at,gain=1):
    i=at%len(dst)
    s=x*gain
    n=min(len(s),len(dst)-i)
    dst[i:i+n]+=s[:n]
    if n<len(s):
        dst[:len(s)-n]+=s[n:]

def hall(mix,bus,time,size,seed):
    rng=np.random.default_rng(seed)
    taps=np.array([0,.0024,.0068,.013,.016,.023,.030,.043,.057,.076],dtype='f')
    for ch in range(2):
        t=axis(seconds(size*1.15))
        z=np.maximum(0,t-time-.004)
        drive=rng.standard_normal(len(t),dtype='f')
        tail=(equalize(drive,2700,'low')*np.exp(-z*6.9/size)+.27*equalize(drive,8800,'low')*np.exp(-z*12/size))
        tail*=np.minimum(z/.023,1)
        tail=equalize(tail,153)
        ir=tail/np.linalg.norm(tail)
        for j,tap in enumerate(taps):
            direct=time+tap+rng.random()*.003
            ir[seconds(direct)]+=(1 if (j+ch)%3 else -1)*.39*.88**j
        ir=equalize(ir,9000,'low')
        for i in range(0,len(bus),rate*6):
            addloop(mix[ch],signal.fftconvolve(bus[i:i+rate*6],ir),i)

def dynamics(mix):
    chunk=441
    blocks=len(mix[0])//chunk
    x=mix[:,:blocks*chunk].reshape(2,blocks,chunk)
    peaks=np.max(np.abs(x),axis=(0,2))
    peaks[-1]=max(peaks[-1],np.max(np.abs(mix[:,-chunk:])))
    rms=np.sqrt(np.mean(x*x,axis=(0,2)))
    return peaks,rms

def measure(mix):
    stages=np.array([[1.5308412300503476,-2.650979995154729,1.1690790799215869,1,-1.6636551132560204,.7125954280732254],[1,-2,1,1,-1.9891696736297957,.9891990357870394]],dtype='f')
    n=rate//10
    energies=[]
    for at in range(0,mix.shape[1]-n+1,n):
        x=mix[:,at:at+n]
        if not at: state=signal.sosfilt_zi(stages)[:,None,:]*np.zeros((1,2,1),dtype=stages.dtype)
        y,state=signal.sosfilt(stages,x,zi=state,axis=1)
        energies.append((y*y).sum()/n)
    win=np.convolve(energies,[.25]*4,'valid')
    good=win[win>win.mean()*.1]
    return -.691+10*np.log10(good.mean())

def automate(mix,gain):
    for i in range(0,len(mix[0]),rate):
        frames=min(rate,len(mix[0])-i)
        envelope=np.interp((i+np.arange(frames))/441-.5,np.arange(len(gain)),gain)
        mix[:,i:i+frames]*=envelope.astype('f')

def master(mix,lufs=-18):
    _,rms=dynamics(mix)
    loud=ndimage.gaussian_filter1d(rms,8,mode='wrap')
    automate(mix,np.minimum(1.,(np.mean(loud)*1.14/(loud+.000001))**.42))
    mix*=float(10**((lufs-measure(mix))/20))
    peaks,_=dynamics(mix)
    limit=ndimage.maximum_filter1d(peaks,9,mode='wrap')
    automate(mix,ndimage.gaussian_filter1d(np.minimum(1.,.745/(limit+1e-8)),1.15,mode='wrap'))
    peaks,rms=dynamics(mix)
    print('LUFS %5.2f   peak %5.2f   10/90 %% RMS %.2f %.2f'%(measure(mix),20*np.log10(peaks.max()),*list(20*np.log10(np.percentile(rms,[10,90])))))
    return mix

bows={'violin','viola','cello','fiddle'}
winds={'reed','sax','fife','flute','flair','oboe','bassoon','trumpet','horn','muted','trombone','whistle','accordion'}
keyboard={'grand','soft','harp','folk','vibes','marimba','zither','strum','kalimba','glock','dulcimer'}
drums={'swish','broom','hat','ride','ride2','snare','tap','kick','brush','splash','swell','shaker','cajon','bongo','conga','rim','tamb','sleigh','mallet','clap','wood','gong','cascara','sand','tom','earth','cabasa','bellTree'}
plucks={'bass','bass2','low','pluck'}
staccato={'pip','spic','cspic','hs','ts'}
family={}
for group,names,params in [
    ('bow',bows,(.23,.11,.25,75)),
    ('wind',winds,(.16,.035,.098,62)),
    ('key',keyboard,(.12,.001,.24,49)),
    ('drum',drums,(.10,.001,.08,37)),
    ('pluck',plucks,(.10,.001,.105,38)),
    ('short',staccato,(.16,.006,.08,70))]:
    for name in names:family[name]=params
seat={
    'bass':.02,'bass2':.02,'low':.29,'pluck':-.40,'grand':-.25,'soft':-.21,
    'violin':-.47,'viola':.19,'cello':.4,'sax':.14,'reed':.02,'pip':.035,
    'ride':.42,'ride2':.42,'hat':-.39,'snare':-.17,'tap':-.15,'brush':.12,
    'splash':-.44,'swell':.29,'vibes':.36,'flute':-.09,'flair':-.09,
    'oboe':.12,'horn':.29,'harp':-.49,'zither':.17,'bassoon':.16,'spic':-.48,'cspic':.32}

def brushes(name,index):
    rng=np.random.default_rng(index+136)
    n=seconds(.52 if name=='broom' else .265)
    t=axis(n)
    sound=rng.standard_normal(n,dtype='f')
    hairs=rng.random(n,dtype='f')**9
    swish=equalize(sound*hairs,[770,9500],'bandpass')
    drum=read(root/'samples/snare-60.wav')[1][:seconds(.135)]
    membrane=signal.fftconvolve(sound*hairs,equalize(drum,[150,4400],'bandpass'))[:n]
    x=normalize(swish)*.38+normalize(membrane)*.67
    if name=='swish':
        x*=np.minimum(t/.017,1)*np.exp(-t*17)
    else:
        x*=np.minimum(t/.128,1)*np.exp(-np.maximum(0,t-.125)*8)
    x*=1+.05*np.sin(193*t)
    x[-100:]*=fade(100)[::-1]
    return x,(.066 if name=='broom' else .008),0

for instrument in ['swish','broom']:
    keys[instrument]=list(range(58,64))

@lru_cache(maxsize=44)
def sample(name,number):
    if name in ('swish','broom'):return brushes(name,number)
    tag=name+'-'+str(number)
    data=tuning[tag]
    r,y=read(root/'samples'/(tag+'.wav'),6.8)
    if r!=rate:
        y=signal.resample_poly(y,rate,r)
    send,rise,tail,low=family[name]
    if name in ('bass','bass2','kick','cello','earth'):low=29
    if name in ('hat','ride','ride2','shaker','sand','splash','swell','sleigh'):low=490
    if name in keyboard or name in winds or name in staccato:
        low=max(low,min(280,.52*440*2**((number-69)/12)))
    y=equalize(y,low)
    if name in ('ride','ride2','tap','hat','snare'):y=equalize(y,8200,'low')
    if name in ('bass','bass2','low'): y=equalize(y,3500,'low')
    start=max(0,data['start']-.006)
    attack=max(0,data['attack']-start)
    if name in bows:
        start=max(start+.1,min(data['attack']+.13,1.75))
        attack=.07
    elif name in winds:
        start=max(start,data['attack']-.062)
        attack=min(.05,max(.012,data['attack']-start))
    elif name in drums:
        attack=min(.01,attack)
    else:attack=min(.024,attack)
    y=y[seconds(start):].copy()
    k=min(len(y)//882,108 if name in winds or name in bows else 28)
    sections=np.sqrt(np.mean(y[:k*882].reshape(k,882)**2,axis=1))
    ref=np.mean(np.sort(sections)[-min(k,5 if name in drums else 9):])
    y/=ref
    return y,attack,0 if name in drums else data['cents']

def play(name,n,hold,rng,slow=1,lift=0):
    nn=min(keys[name],key=lambda x:abs(x-n))
    wave,lead,tune=sample(name,nn)
    send,rise,tail,_=family[name]
    step=2**((n-nn+(rng.uniform(-2,2)-tune)/100)/12)
    if name in ('bass','bass2','low'):tail=.077
    if name=='soft':tail=.31
    if name=='harp':tail=.56
    if name in bows:tail=.16
    if name in winds:tail=min(.135,hold*.32)
    if name in staccato:hold=max(hold,.235)
    if name in drums and name!='swell':tail=min(.22,hold*.6)
    if name in bows:
        rise=min(hold*.57,rise*slow)
        lead=rise*.59
    if name in winds:
        rise=min(hold*.39,rise*slow)
    length=int(min(seconds(hold+tail)+seconds(lead/step),len(wave)/step-2))
    t=axis(length)
    phase=t*step
    if name in winds and hold>.2:
        depth={'sax':.0024,'reed':.001,'horn':.0006,'flute':.0017}.get(name,.0016)
        speed=rng.uniform(4.3,5.6)*2*pi
        depth*=rng.uniform(.7,1.26)
        phase+=np.sin(t*speed)*depth/speed*np.clip((t-.07)*3.4,0,1)
        phase+=rng.uniform(.00014,.00052)*np.exp(-t/.045)
    phase*=rate
    j=phase.astype('i').clip(0,len(wave)-2)
    f=phase-j.astype('f')
    x=wave[j]+(wave[j+1]-wave[j])*f
    k=min(length,seconds(rise))
    x[:k]*=fade(k)
    k=min(length,seconds(tail))
    x[-k:]*=fade(k)[::-1]
    if name in bows|winds:
        u=t/t[-1]
        arch=.76+.28*np.sin(pi*u)+lift*(u-.4)
        x*=arch
    if name in ('grand','soft') and n>=68:x*=.92
    return x,lead/step,send

@dataclass
class Event:
    instrument:str
    pitch:float
    start:float
    hold:float
    force:float
    pan:float
    wet:float
    rise:float
    tilt:float

class Song:
    def __init__(self,name,title,tempo,meter=4,swing=.5,seed=33,room=(.027,1.57),wet=1):
        self.name,self.title=name,title
        self.tempi=tempo
        self.at=np.cumsum([0]+[60*meter/n for n in tempo])
        self.meter=meter
        self.swing=swing
        self.seed=seed
        self.rng=random.Random(seed)
        self.events=[]
        self.room=room
        self.wet=wet
        self.transpose=0
    def time(self,bar,beat):
        b=floor(beat/self.meter)
        bar+=b
        beat-=b*self.meter
        part=beat%1
        beat+=(self.swing-.5)*2*min(part,1-part)
        laps,i=divmod(bar,len(self.tempi))
        return self.at[i]+self.at[-1]*laps+beat*60/self.tempi[i]
    def put(self,b,t,inst,n,d,g,pan=None,lag=0,wet=1,rise=1,tilt=0,jitter=.009):
        if not g:return
        hold=(self.time(b,t+d)-self.time(b,t))*self.rng.uniform(.969,1.029)
        pitch=midi(n)+(self.transpose if inst not in drums else 0)
        start=self.time(b,t)+lag+self.rng.uniform(-jitter,jitter)
        p=seat.get(inst,0) if pan is None else pan
        if inst in ('grand','soft','harp'):p+=(pitch-65)*.008
        self.events.append(Event(inst,pitch,start,hold,g*self.rng.uniform(.963,1.037),p,wet,rise,tilt))
    def chord(self,b,t,inst,pitches,d,g,pan=None,strum=.011,**options):
        if isinstance(pitches,str): pitches=pitches.split()
        lag=options.pop('lag',0)
        for i,n in enumerate(pitches):
            self.put(b,t,inst,n,d,g*(1 if i==len(pitches)-1 else .86),pan,lag=lag+i*strum,**options)
    def line(self,b,inst,notes,force=1,pan=None,t=0,gate=.88,offset=0,unit=.5,wet=1,lag=0):
        for block in notes.strip().split('|'):
            for token in block.split():
                name,duration,art=re.fullmatch(r'([A-G][b#]?[0-8]|-)([0-9.]*)([^0-9.]*)',token).groups()
                units=float(duration or 1)*unit
                if name!='-':
                    mult=(1.17 if '!' in art else .71 if '?' in art else 1)
                    mult*=1.04 if t==0 else (.936 if t%1 else .994)
                    length=units*(.51 if '*' in art else 1.03 if '~' in art else gate)
                    part='pip' if inst=='reed' and '*' in art and length<.49 else inst
                    if inst=='grand' and '?' in art:part='soft'
                    breath=.032 if ':' in art else -.029 if '+' in art else 0
                    self.put(b,t,part,midi(name)+offset,length,force*mult,pan,lag=lag+breath,wet=wet,tilt=(.28 if '<' in art else -.25 if '>' in art else 0))
                t+=units
            if abs(t-self.meter)>.0001:raise ValueError((b,block,t,self.meter))
            t=0
            b+=1
    def render(self,cut=None,solo=None):
        length=self.at[cut] if cut else self.at[-1]
        count=seconds(length)
        rng=random.Random(self.seed+132)
        mix=np.zeros((2,count),dtype='f')
        aux=np.zeros(count,dtype='f')
        print(self.title,'%.3f seconds'%length,len(self.events),'notes',flush=True)
        for e in sorted(self.events,key=lambda v:v.start):
            if e.start>=length or solo and e.instrument not in solo:continue
            x,lead,send=play(e.instrument,e.pitch,e.hold,rng,e.rise,e.tilt)
            at=seconds(e.start-lead)
            theta=(1+max(-.97,min(.97,e.pan)))*pi/4
            for channel,gain in enumerate((cos(theta),sin(theta))):
                addloop(mix[channel],x,at,e.force*gain)
            addloop(aux,x,at,e.force*e.wet*send*self.wet)
        sample.cache_clear()
        hall(mix,aux,*self.room,self.seed+13)
        del aux
        master(mix)
        file=root/'study.wav' if cut or solo else destination/'music'/(self.name+'.wav')
        write(file,mix.T)
        if not cut and not solo:register('music',self.name,file,count,2,title=self.title,tempi=self.tempi,meter=self.meter)
        print(file)
