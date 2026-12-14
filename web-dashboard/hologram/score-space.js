const stages = {
  skyline: {delay: .019, tail: .44, air: .31, send: .203, presence: 2.8, seats: [.085,-.35,.50,-.56,-.14,.39]},
  columns: {delay: .042, tail: .37, air: .46, send: .147, presence: 3.3, seats: [.02,-.52,.57,-.7,-.22,.41]},
  ribbon:  {delay: .064, tail: .81, air: .29, send: .284, presence: 3.4, seats: [.102,-.25,.64,-.51,-.13,.57]},
  ring:    {delay: .031, tail: .61, air: .4, send: .223, presence: 3, seats: [.066,-.26,.54,-.49,-.13,.44]},
  stack:   {delay: .078, tail: .73, air: .25, send: .279, presence: 3.7, seats: [-.03,-.49,.59,-.7,-.31,.48]},
  deck:    {delay: .011, tail: .29, air: .52, send: .191, presence: 2.3, seats: [.01,-.28,.39,-.45,-.17,.32]},
  beams:   {delay: .027, tail: .49, air: .34, send: .214, presence: 3.1, seats: [.07,-.38,.58,-.54,-.27,.42]},
  heat:    {delay: .051, tail: .64, air: .4, send: .238, presence: 3.6, seats: [.03,-.56,.62,-.78,-.26,.43]},
};

function stage(kind) {
  return Object.hasOwn(stages,kind) ? stages[kind] : stages.skyline;
}

export function seating(kind) {
  return stage(kind).seats;
}

const responses=new WeakMap();

function responseChannel(sample,rate,place,ear,seed) {
  const first=Math.round(place.delay*rate*(ear ? 1.117 : 1));
  const decay=Math.exp(-6.91/(sample.length-first));
  const damping=(1-place.air)*48000/rate;
  const fill=.0035*rate;
  let env=1, last=0, energy=0;
  for(let i=first;i<sample.length;i++) {
    seed=Math.imul(seed,1664525)+1013904223|0;
    const mix=Math.min(.93,damping*(.34+env*.63));
    last+=mix*(seed/2147483648-last);
    const value=last*env*Math.min(1,(i-first)/fill);
    sample[i]=value;
    energy+=value*value;
    env*=decay;
  }
  const gain=.77/Math.sqrt(energy);
  for(let i=first;i<sample.length;i++) sample[i]*=gain;
  for(let i=0;i<7;i++){
    seed=Math.imul(seed,1664525)+1013904223|0;
    const tap=first+Math.round(rate*i*(.0047+place.delay*.35+.0029*(seed/2147483648)));
    sample[tap]+=(ear===i%2?.45:-.32)*.68**i;
  }
  return seed;
}

function reflection(context,place) {
  let library=responses.get(context);
  if (!library) responses.set(context,library=new Map());
  if (library.has(place)) return library.get(place);
  const {delay,tail}=place;
  const rate=context.sampleRate;
  const length=Math.ceil((tail+delay)*rate);
  const buffer=context.createBuffer(2,length,rate);
  const seed=responseChannel(buffer.getChannelData(0),rate,place,0,length+7);
  responseChannel(buffer.getChannelData(1),rate,place,1,seed);
  const room={buffer,draining:null,ready:0,sink:null,played:false};
  library.set(place,room);
  return room;
}

function hall(context,room) {
  const space=context.createConvolver();
  space.normalize=false;
  space.buffer=room.buffer;
  return space;
}

export function* prepareSpace(context,kind) {
  const room=reflection(context,stage(kind));
  yield;
  if(!room.played && !room.draining) room.draining=hall(context,room);
}

export function scoreSpace(context,destination,kind) {
  const place=stage(kind);
  const input=context.createBiquadFilter();
  input.type='peaking';
  input.frequency.value=308;
  input.Q.value=.83;
  input.gain.value=-1.32;
  const air=context.createBiquadFilter();
  air.type='highshelf';
  air.frequency.value=1250;
  air.gain.value=place.presence+1.45;
  const high=context.createBiquadFilter();
  high.type='highpass';
  high.frequency.value=215;
  high.Q.value=.62;
  high.channelCount=1;
  high.channelCountMode='explicit';
  const room=reflection(context,place);
  room.played=true;
  let space;
  if(room.draining && context.currentTime>=room.ready){
    space=room.draining;
    room.draining=null;
    space.disconnect();
  } else {
    space=hall(context,room);
  }
  const wet=context.createGain();
  wet.gain.value=place.send;
  input.connect(air);
  air.connect(destination);
  air.connect(high);
  high.connect(space);
  space.connect(wet);
  wet.connect(destination);
  return {input,stop(){
    if(!space) return;
    for(const node of [input,air,high,space,wet]) node.disconnect();
    if(!room.draining && context.state!=='closed'){
      if(!room.sink){
        room.sink=context.createGain();
        room.sink.gain.value=0;
        room.sink.connect(context.destination);
      }
      space.connect(room.sink);
      room.draining=space;
      room.ready=context.currentTime+room.buffer.duration+.05;
    }
    space=null;
  }};
}
