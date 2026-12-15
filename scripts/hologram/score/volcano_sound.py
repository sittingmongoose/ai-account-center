from foley import *

def cinders(rng,d,n):
    x=allocate(d)
    y=capture('fire-1',.056,3.981,1,167,8360)
    for _ in range(n):
        k=seconds(rng.uniform(.021,.113))
        start=rng.integers(0,len(y)-k)
        z=y[start:start+k].copy()
        put(x,smooth(tape(z,rng.uniform(.56,1.583)),.0014,.022),rng.uniform(0,d),rng.uniform(.037,1)**2)
    return normalize(x)

def ring():
    rng=np.random.default_rng(963)
    def bed(name,x,f=.674,rms=.083):
        export('ring',name,overlap(x,f),True,rms)
    d=15.86
    x=capture('fire.wav',8.79,d,1,49,1191)
    y=capture(491300,1.07,8.47,.581,42,829)
    put(x,smooth(y,.792,1.11),.481,.683)
    x+=.329*dapple(rng,d,832,6.553,.894)
    bed('magmaVent',x,1.041,.089)
    x=capture(778358,5.659,4.488,.704,153,5531)
    x+=.419*dapple(rng,len(x)/rate,460,2.615,.547)
    x+=.276*cinders(rng,len(x)/rate,97)
    bed('fumaroleJet',x,.592,.069)
    d=16.37
    x=capture('fire.wav',1.153,d,1,259,9820)
    x+=.461*cinders(rng,d,823)
    x+=.262*grit(rng,d,1825,1342,8732,.011)
    bed('basaltCrackle',x,.637,.079)
    x=capture('Dark',34.66,2.26,.991,62,2530)
    x+=.372*cinders(rng,len(x)/rate,246)
    bed('boltRip',x,.377,.106)
    x=allocate(5.938)
    put(x,smooth(capture('Dark',31.837,1.418,.841,131,6825),.007,.536),.002,.664)
    put(x,smooth(capture('Dark',34.61,5.184,1.037,37,2983),.071,.948),.089,1.173)
    put(x,smooth(capture('Dark',35.13,3.034,.628,31,342),.043,1.247),.247,.513)
    put(x,smooth(capture(589868,1.349,.449,.812,118,5650),.003,.183),.014,.634)
    put(x,strike('earth',44,.84),.046,.794)
    echo(x,[(.188,.204),(.363,.177),(.654,.124),(1.013,.073)],59,2115)
    export('ring','thunderhead',x,False,.104)
    x=allocate(1.161)
    put(x,smooth(capture(491300,.377,1.018,1.106,86,3236),.041,.548),0,.836)
    put(x,smooth(capture(351422,1.04,.738,.741,174,4860),.025,.476),.031,.357)
    put(x,strike('earth',53,.421),.04,.624)
    put(x,smooth(dapple(rng,.566,74,4.823,1.158),.036,.351),.012,.314)
    echo(x,[(.082,.127),(.196,.097)],91,1720)
    export('ring','ventBurst',x,False,.091)

if __name__=='__main__':ring()
