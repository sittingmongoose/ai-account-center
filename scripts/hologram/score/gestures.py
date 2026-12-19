from foley import allocate,root,destination,axis,level,noise,dapple,grit,filtered,strike,hit,put,normalize,echo,seconds,write,register,smooth,shape,tape
import numpy as np

lengths=dict(tap=.178,grab=.264,spin=1.158,expand=.634,collapse=.557,chart=1.025,replay=2.048,style=.381,on=.67)
levels=dict(tap=.076,grab=.078,spin=.063,expand=.076,collapse=.073,chart=.078,replay=.068,style=.077,on=.077)
voices={
    'skyline':('soft','vibes',[51,58,63,67,70,72,75,79],.024),
    'ribbon':('harp','glock',[43,50,55,59,62,67,71,74],.051),
    'columns':('strum','low',[50,57,62,66,69,71,74,78],.018),
    'beams':('pluck','low',[48,55,60,64,67,69,72,76],.036),
    'ring':('marimba','cspic',[46,53,58,62,65,67,70,74],.065),
    'stack':('folk','harp',[45,52,57,61,64,66,69,73],.089),
    'deck':('zither','folk',[50,57,62,64,69,71,74,76],.015),
    'heat':('vibes','grand',[41,48,53,57,60,65,69,72],.047)
}
emblems={
    'skyline':([0,.109,.247,.53,.736],[2,3,4,5,6],[.65,.33,.57,.41,1]),
    'ribbon':([0,.065,.15,.264,.4,.695],[2,3,4,6,7,5],[.49,.33,.33,.45,.59,.86]),
    'columns':([0,.203,.278,.488,.677],[2,4,3,2,4],[.71,.81,.33,.63,.86]),
    'beams':([0,.094,.36,.458,.617],[1,3,2,4,6],[.61,.65,.63,.36,.9]),
    'ring':([0,.144,.235,.474,.594,.789],[2,4,3,2,4,6],[.87,.41,.43,.72,.62,.76]),
    'stack':([0,.122,.212,.317,.445,.74],[1,2,4,5,7,6],[.68,.41,.38,.47,.7,.81]),
    'deck':([0,.087,.293,.515,.593],[5,4,2,3,4],[.35,.76,.61,.39,.94]),
    'heat':([0,.123,.385,.468,.671],[2,4,3,4,5],[.62,.79,.43,.35,.96])
}

from tactile import contact,stroke

def gesture(kind,name,seed):
    d=lengths[name]
    x=allocate(d)
    a,b,p,delay=voices[kind]
    tap,grab=contact(kind)
    rng=np.random.default_rng(seed)
    def tone(i,t,g=.68,short=.3,second=False):
        inst=b if second else a
        n=p[i]
        if inst=='glock':n+=12;g*=.26
        if inst=='low':n-=12
        if inst=='strum':g*=.8
        y=strike(inst,n,short,seed)
        if inst=='strum':y=filtered(y,73,3550)
        if inst=='pluck' and kind=='beams':y=filtered(y,82,4600)
        put(x,y,t,g if name=='on' else .41*g)
    def press(at,which=0,loudness=.712,pace=1):
        sound=tap if which==0 else grab
        y=tape(sound,pace)
        y=smooth(y[:seconds(min(.23,d-at))],.00043,.032)
        put(x,normalize(y),at,loudness)
    def slide(at,duration,peak,amount,curve=.77,opening=True):
        y=stroke(rng,kind,duration,curve,opening)
        points=[(0,0),(duration*peak*.56,.462),(duration*peak,1),(duration*(peak+.51*(1-peak)),.57),(duration,0)]
        put(x,shape(y,points),at,amount)
    if name=='tap':
        press(0,0,.826)
    elif name=='grab':
        press(0,1,.885)
        slide(.026,.165,.46,.448,.33,False)
        press(.114,0,.319,.827)
    elif name=='spin':
        press(0,1,.353)
        slide(.003,.566,.382,.773,.827)
        slide(.346,.691,.576,.86,.698,False)
        slide(.887,.205,.31,.293,.45)
        tone(2,0,.42,.178)
        tone(4,.397,.321,.247)
        press(.924,0,.232,.813)
    elif name=='expand':
        press(0,0,.395)
        slide(.006,.475,.526,.766,1.214)
        press(.366,0,.399,1.252)
        tone(2,.01,.443,.211)
        tone(4,.334,.548,.187)
    elif name=='collapse':
        slide(0,.313,.672,.616,1.022,False)
        tone(3,0,.312,.201)
        press(.269,1,.758,.834)
        tone(1,.28,.622,.173)
    elif name=='style':
        press(.001,0,.627,1.162)
        slide(.02,.198,.64,.35,.776)
        press(.136,1,.589,1.191)
        tone(3,.004,.324,.083)
        tone(5,.164,.528,.109)
    elif name=='on':
        press(0,0,.163)
        tone(2,0,.68,.225)
        tone(3,.04,.47,.183,True)
        tone(4,.128,.85,.239)
        tone(6,.205,.485,.256,True)
    elif name=='chart':
        slide(.013,.592,.414,.546)
        times,index,gain=emblems[kind]
        for j,(at,n,v) in enumerate(zip(times,index,gain)):
            press(at*.982,int(j==len(times)-1),v*.842,.79+at*.78)
        tone(2,.004,.382,.193)
        tone(4,times[-1]*.983,.597,.203)
    elif name=='replay':
        times,index,gain=emblems[kind]
        press(.006,1,.479)
        slide(.006,.914,.72,.849,1.32,False)
        press(.721,0,.354,.756)
        slide(.756,.941,.358,.726,1.41)
        for j,(at,n,v) in enumerate(zip(times,index,gain)):
            press(.826+at*1.158,0,v*.543,.766+at*.63)
        tone(4,.018,.37,.278)
        tone(1,.71,.356,.237)
        tone(2,1.398,.531,.438)
        tone(4,1.464,.477,.375,True)
        press(1.511,1,.396,.81)
    echo(x,[(delay*.51,.217),(delay,.189),(delay*1.71,.132),(delay*3.033,.11),(delay*4.27,.048)])
    if name in ('chart','replay','spin','on'):
        tail=noise(rng,.426,411,4560)
        ir=tail*np.exp(-axis(len(tail))*15)
        import scipy.signal as signal
        x+=.15*signal.fftconvolve(x,ir/np.linalg.norm(ir))[:len(x)]
    return level(smooth(filtered(x,74,12600),.0016,d*.206),levels[name],.658)

def build(kind):
    samples=[]
    for j,name in enumerate(lengths):
        x=gesture(kind,name,1346+89*list(voices).index(kind)+j)
        file=destination/'cues'/(kind+'-'+name+'.wav')
        write(file,x)
        register('cues',kind+'-'+name,file,len(x),1)
        samples.extend([x,allocate(.232)])
    write(root/(kind+'-gestures.wav'),np.concatenate(samples))

if __name__=='__main__':
    for kind in voices:build(kind)
