// SPDX-License-Identifier: 0BSD
import React from 'react';
import { HelpCircle, Image as ImageIcon } from 'lucide-react';
import type { Visual, VisualType } from '../../../types/bi';
import { useTranslation } from '../../../i18n';

/** Visuais sem consulta de dados: forma, imagem e o marcador de "não suportado". */
export function isStaticVisual(type: VisualType): boolean {
  return type === 'shape' || type === 'image' || type === 'unsupported';
}

const ShapeGraphic: React.FC<{ kind?: string; fill: string }> = ({ kind, fill }) => {
  // Geometrias além de elipse/linha saem como retângulo (o arquivo original fica intacto).
  const oval = kind === 'oval' || kind === 'ellipse';
  return (
    <div
      data-testid="static-shape"
      data-shape={kind || 'rectangle'}
      className="w-full h-full"
      style={{ backgroundColor: fill, borderRadius: oval ? '50%' : 0 }}
    />
  );
};

export const StaticVisual: React.FC<{ visual: Visual }> = ({ visual }) => {
  const { t } = useTranslation();
  const pbi = visual.pbi;

  if (visual.type === 'shape') {
    return (
      <div className="relative w-full h-full">
        <ShapeGraphic kind={pbi?.shapeKind} fill={pbi?.shapeFill || '#cbd5e1'} />
        {visual.formatConfig.textContent && (
          <span className="absolute inset-0 flex items-center justify-center text-center text-xs font-medium text-slate-900 whitespace-pre-wrap">
            {visual.formatConfig.textContent}
          </span>
        )}
      </div>
    );
  }

  if (visual.type === 'image') {
    return pbi?.imageDataUrl ? (
      <img src={pbi.imageDataUrl} alt={visual.title} draggable={false} className="w-full h-full object-contain" />
    ) : (
      <div className="w-full h-full flex flex-col items-center justify-center gap-1 text-slate-400 text-[11px] text-center">
        <ImageIcon className="w-5 h-5" />
        <span>{t.visualCard.imageUnavailable}</span>
      </div>
    );
  }

  return (
    <div role="note" className="w-full h-full flex flex-col items-center justify-center gap-1.5 text-center p-2 border border-dashed border-amber-400/70 rounded">
      <HelpCircle className="w-6 h-6 text-amber-500" />
      <span className="text-xs font-semibold text-slate-700 dark:text-slate-200">{t.visualCard.unsupportedTitle}</span>
      <code className="text-[11px] text-amber-700 dark:text-amber-400 break-all">{pbi?.visualType || '?'}</code>
      <span className="text-[10px] text-slate-500 dark:text-slate-400">{t.visualCard.unsupportedHint}</span>
    </div>
  );
};
