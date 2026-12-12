function varargout = max(varargin)
% Accepts Matlab's 'omitnan'/'omitmissing' flags, which match Octave's default of skipping NaN,
% and Matlab's max(x,[]) (empty second argument, default dimension).
flags = cellfun(@(a) ischar(a) && any(strcmpi(a, {'omitnan', 'omitmissing'})), varargin);
args = varargin(~flags);
if numel(args) == 2 && isempty(args{2}) && ~isempty(args{1})
    args = args(1);
end
if numel(args) == 2 && isempty(args{1}) && isempty(args{2})
    varargout{1} = [];
    return;
end
outputs = nargout;
if outputs < 1, outputs = 1; end
[varargout{1:outputs}] = builtin('max', args{:});
end
