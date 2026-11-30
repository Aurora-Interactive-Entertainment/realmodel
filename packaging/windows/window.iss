// 仅接管安装主窗体的装饰和非交互区域，移动、最小化和取消仍交给系统与 Inno。
const
  HitTest = $0084;
  TransparentHit = -1;
  CaptionHit = 2;
  MinimizeWindow = 6;

var
  DragCallback: NativeInt;
  DragSurfaces: array of HWND;
  CloseAction: TBitmapButton;

function HookWindow(Wnd: HWND; Callback, Id, Data: NativeInt): BOOL;
  external 'SetWindowSubclass@comctl32.dll stdcall';
function UnhookWindow(Wnd: HWND; Callback, Id: NativeInt): BOOL;
  external 'RemoveWindowSubclass@comctl32.dll stdcall';
function DefaultMessage(Wnd: HWND; Msg: UINT; W: WPARAM; L: LPARAM): LRESULT;
  external 'DefSubclassProc@comctl32.dll stdcall';
function ShowNativeWindow(Wnd: HWND; Command: Integer): BOOL;
  external 'ShowWindow@user32.dll stdcall';

function DragMessage(Wnd: HWND; Msg: UINT; W: WPARAM; L: LPARAM; Id, FormHandle: NativeInt): LRESULT;
begin
  if Msg = HitTest then begin
    // 装饰子控件把命中测试交回主窗体；系统把这些位置当作可拖动标题区。
    if Wnd = FormHandle then Result := CaptionHit else Result := TransparentHit;
  end else
    Result := DefaultMessage(Wnd, Msg, W, L);
end;

procedure EnableDragging(Surface: TWinControl);
var
  I, Count: Integer;
  Child: TControl;
begin
  if not HookWindow(Surface.Handle, DragCallback, 1, WizardForm.Handle) then
    RaiseException('无法初始化安装窗体的拖动区域。');
  Count := GetArrayLength(DragSurfaces);
  SetArrayLength(DragSurfaces, Count + 1);
  DragSurfaces[Count] := Surface.Handle;
  for I := 0 to Surface.ControlCount - 1 do begin
    Child := Surface.Controls[I];
    if (Child is TPanel) or (Child is TNewNotebook) or
       (Child is TNewNotebookPage) or (Child is TNewStaticText) then
      EnableDragging(TWinControl(Child));
  end;
end;

procedure WindowAction(Sender: TObject);
begin
  if Sender <> CloseAction then ShowNativeWindow(WizardForm.Handle, MinimizeWindow)
  else if WizardForm.CurPageID = wpFinished then
    SendMessage(WizardForm.NextButton.Handle, ButtonClick, 0, 0)
  else WizardForm.Close;
end;

function WindowButton(X: Integer; IsClose: Boolean): TBitmapButton;
var
  Bmp: TBitmap;
  S: Integer;
begin
  Result := TBitmapButton.Create(WizardForm);
  Result.Parent := WizardForm;
  Result.AutoSize := False;
  Result.SetBounds(X, 0, ScaleX(44), ScaleY(35));
  Result.BackColor := Paper;
  Result.Center := True;
  Result.Cursor := crHand;
  Result.OnClick := @WindowAction;
  if IsClose then Result.Caption := '关闭' else Result.Caption := '最小化';
  Result.Hint := Result.Caption;
  Result.ShowHint := True;
  Bmp := Result.Bitmap;
  S := ScaleX(12);
  Bmp.Width := S + 1;
  Bmp.Height := S + 1;
  Bmp.Canvas.Brush.Color := Paper;
  Bmp.Canvas.Pen.Color := Paper;
  Bmp.Canvas.Rectangle(0, 0, S + 1, S + 1);
  Bmp.Canvas.Pen.Color := Ink;
  Bmp.Canvas.Pen.Width := ScaleX(1);
  if IsClose then begin
    Bmp.Canvas.MoveTo(1, 1); Bmp.Canvas.LineTo(S, S);
    Bmp.Canvas.MoveTo(S - 1, 1); Bmp.Canvas.LineTo(0, S);
  end else begin
    Bmp.Canvas.MoveTo(0, S div 2); Bmp.Canvas.LineTo(S, S div 2);
  end;
end;

procedure BuildWindowBar;
var
  H, W, OriginalHeight: Integer;
begin
  H := ScaleY(36);
  W := WizardForm.ClientWidth;
  OriginalHeight := WizardForm.ClientHeight;
  WizardForm.BorderStyle := bsNone;
  WizardForm.ClientWidth := W;
  WizardForm.ClientHeight := OriginalHeight + H;
  WizardForm.OuterNotebook.Height := WizardForm.OuterNotebook.Height - H;
  WizardForm.OuterNotebook.Top := H;
  Rule(WizardForm, ScaleX(18), ScaleY(13), ScaleX(10), ScaleY(10), Vermilion);
  TextAt(WizardForm, ScaleX(35), ScaleY(8), 11, 'RealModel', 'Arial', True);
  Rule(WizardForm, 0, H - ScaleY(1), W, ScaleY(1), Ink);
  WindowButton(W - ScaleX(88), False);
  CloseAction := WindowButton(W - ScaleX(44), True);
end;

procedure DeinitializeSetup;
var
  I: Integer;
begin
  // 在 Pascal 回调释放前解除所有挂接，包括提前取消安装的路径。
  for I := 0 to GetArrayLength(DragSurfaces) - 1 do
    UnhookWindow(DragSurfaces[I], DragCallback, 1);
end;
