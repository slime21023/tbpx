export interface NavItem {
  title: string;
  href: string;
  description: string;
  keywords: string[];
  children?: NavItem[];
}

export const NAV_ITEMS: NavItem[] = [
  {
    title: 'Overview',
    href: '/',
    description: 'Lightweight pure-Rust tabular dirty data preprocessing workspace for CJK commercial reports.',
    keywords: ['tbpx', 'overview', 'rust', 'workspace', 'parquet', 'csv', 'xlsx'],
  },
  {
    title: 'Getting Started',
    href: '/getting-started',
    description: 'Install tbpx, configure Cargo feature flags, and run your first streaming pipeline.',
    keywords: ['install', 'cargo', 'features', 'quickstart', 'demo', 'setup'],
  },
  {
    title: 'Core Library (tbpx)',
    href: '/library',
    description: 'Primitives API guide: ir, clean, parse, ingest, structure, profile, RowStreamExt, and CellParser.',
    keywords: ['ir', 'clean', 'parse', 'ingest', 'structure', 'profile', 'decimal', 'roc', 'streaming'],
  },
  {
    title: 'Engine & Agent CLI',
    href: '/cli',
    description: 'Stateless Agent-first CLI subcommands, JSON envelope contract, exit codes, Spec schema, and constraints.',
    keywords: ['cli', 'agent', 'inspect', 'plan', 'dry-run', 'run', 'schema', 'quarantine', 'parquet', 'constraints'],
  },
  {
    title: 'Taiwan Open Data Case Studies',
    href: '/case-studies',
    description: 'Four real-world Taiwan government open datasets validated end-to-end with tbpx CLI.',
    keywords: ['taiwan', 'open data', 'case studies', 'twse', 'taipei', 'hsinchu', 'big5', 'xlsx'],
    children: [
      {
        title: '1. TWSE Daily Stock (UTF-8 CSV)',
        href: '/case-studies/twse-stock-day',
        description: '7-digit ROC dates, leading-zero alphanumeric stock codes, and Snappy Parquet output.',
        keywords: ['twse', 'stock', 'roc', 'leading zero', '00400A', 'parquet'],
      },
      {
        title: '2. TWSE P/E & Yield (Big5 CSV)',
        href: '/case-studies/twse-bwibbu-big5',
        description: 'Legacy Big5 auto-detection, Chinese preamble skipping, and trailing comma normalization.',
        keywords: ['twse', 'bwibbu', 'big5', 'preamble', 'header detection'],
      },
      {
        title: '3. Taipei Company Registry (HTML Quarantine)',
        href: '/case-studies/taipei-company-html-injection',
        description: 'Tax ID leading-zero protection and quarantining a server-injected HTML error page at row 501.',
        keywords: ['taipei', 'data.taipei', 'html', 'quarantine', 'tax id', 'fault tolerant'],
      },
      {
        title: '4. Hsinchu Public Wi-Fi (.xlsx)',
        href: '/case-studies/hsinchu-wifi-xlsx',
        description: 'Two-pass streaming Excel reader converting a government .xlsx report to Parquet in 7.97 ms.',
        keywords: ['hsinchu', 'xlsx', 'excel', 'two-pass', 'streaming', 'parquet'],
      },
    ],
  },
];

export function flattenNav(items: NavItem[] = NAV_ITEMS): NavItem[] {
  const out: NavItem[] = [];
  for (const item of items) {
    out.push(item);
    if (item.children) {
      out.push(...flattenNav(item.children));
    }
  }
  return out;
}

export function withBase(path: string): string {
  const base = import.meta.env.BASE_URL.replace(/\/$/, '');
  if (path === '/') return base ? `${base}/` : '/';
  return `${base}${path}`;
}
