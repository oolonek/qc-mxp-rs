function values = csaps(x, y, p, xx)
% Matlab csaps(x,y,p,xx) is fnval of the ppform, which extrapolates the end cubic pieces.
% The Octave splines package appends linear extension pieces instead, so they are dropped here.
% csaps_pkg is the package function renamed by run_reference.m.
pp = csaps_pkg(x(:), y(:), p);
pp.breaks = pp.breaks(2:end - 1);
pp.coefs = pp.coefs(2:end - 1, :);
pp.pieces = pp.pieces - 2;
values = ppval(pp, xx);
end
